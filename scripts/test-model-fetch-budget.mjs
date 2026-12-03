// Real HTTP regression. All credentials, data and upstream responses are local fixtures.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { createFixturePanelSession } from './fixtures/panel-session.mjs'

const executable = path.resolve(process.argv[2])
const scenarios = process.argv[3] ? [process.argv[3]] : ['headers', 'body', 'saved-provider', 'saved-account', 'within-budget', 'oversized']
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-model-budget-'))
const upstreamSockets = new Set(), canceled = new Set()
const upstream = http.createServer(async (req, res) => {
  const scenario = req.url.split('/')[1]
  res.on('close', () => { if (!res.writableFinished) canceled.add(scenario) })
  res.setHeader('Content-Type', 'application/json')
  if (scenario === 'oversized') {
    res.end(JSON.stringify({ data: [{ id: 'local-model' }], padding: 'x'.repeat(9 * 1024 * 1024) }))
    return
  }
  if (scenario === 'body') { res.writeHead(200); res.write('{"data":[') }
  await delay(scenario === 'within-budget' ? 8500 : 20000)
  if (res.destroyed) return
  res.end(scenario === 'body' ? '{"id":"local-model"}]}' : '{"data":[{"id":"local-model"}]}')
})
upstream.on('connection', socket => { upstreamSockets.add(socket); socket.on('close', () => upstreamSockets.delete(socket)) })
upstream.listen(0, '127.0.0.1'); await once(upstream, 'listening')
const reserve = http.createServer(); reserve.listen(0, '127.0.0.1'); await once(reserve, 'listening')
const port = reserve.address().port; await new Promise(resolve => reserve.close(resolve))
const base = `http://127.0.0.1:${port}`
const child = spawn(executable, [], { cwd: directory, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'], env: {
  ...process.env, AGENT2API_PROXY_HOME: directory, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
  AGENT2API_PROXY_API_KEY: 'budget-fixture-gateway', AGENT2API_ACCOUNT_KEY: '6'.repeat(64),
  AGENT2API_SELF_UPDATE: '0', AGENT2API_CAPTCHA_ENABLED: '0', AGENT2API_ADMIN_USER: '',
  AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '', AGENT2API_PANEL_PORT: '',
} })
let output = ''
for (const stream of [child.stdout, child.stderr]) stream.on('data', bytes => { output = (output + bytes).slice(-10000) })
const exited = once(child, 'exit')
try {
  let ready = false
  for (let attempt = 0; attempt < 120; attempt++) {
    assert.equal(child.exitCode, null, 'Fixture gateway must stay alive')
    try { const response = await fetch(base + '/health'); if (response.ok) { ready = true; break } } catch {}
    await delay(250)
  }
  assert.ok(ready, 'Fixture gateway must become ready')
  const session = await createFixturePanelSession(base, { username: 'budget-fixture', password: 'fixture-password-local' })
  const headers = { 'x-panel-token': session.accessToken, 'Content-Type': 'application/json' }
  for (const scenario of scenarios) {
    const baseUrl = `http://127.0.0.1:${upstream.address().port}/${scenario}/v1`
    let payload = { baseUrl, protocol: 'chat_completions', apiKey: 'fixture-upstream' }
    if (scenario.startsWith('saved-')) {
      const created = await fetch(base + '/api/custom-providers', { method: 'POST', headers,
        body: JSON.stringify({ name: `Budget ${scenario}`, baseUrl, protocol: 'chat_completions',
          keyGroups: [{ id: 'budget-group', apiKeys: ['fixture-upstream'], models: [], enabled: true }] }) })
      assert.equal(created.status, 200, 'Saved credential fixture must be created')
      const value = await created.json(), channel = value.data || value
      payload = scenario === 'saved-provider' ? { providerId: channel.provider.id }
        : { providerId: channel.provider.id, accountId: channel.accounts[0].id, baseUrl }
    }
    const started = performance.now()
    const pending = fetch(base + '/api/custom-providers/fetch-models', { method: 'POST', headers,
      body: JSON.stringify(payload), signal: AbortSignal.timeout(18000) })
    pending.catch(() => {}) // The final assertion below owns failures while management reads run.
    await delay(200)
    for (const endpoint of process.env.BUDGET_SKIP_MANAGEMENT ? [] : ['/api/plugins', '/api/logs?limit=1', '/api/logs/stats', '/health']) {
      const began = performance.now(), response = await fetch(base + endpoint, { headers, signal: AbortSignal.timeout(2000) })
        .catch(error => { throw new Error(`${endpoint}: ${error.message}; gateway exit=${child.exitCode}`, { cause: error }) })
      assert.equal(response.status, 200, 'Management reads remain available during model fetch')
      await response.json()
      assert.ok(performance.now() - began < 1500, 'Slow model fetch must not stall management reads')
    }
    const response = await pending, body = await response.json(), elapsed = performance.now() - started
    if (scenario === 'oversized') {
      assert.equal(response.status, 502, 'Oversized model catalogs must fail before JSON allocation')
      assert.match(body.error?.message || body.error, /模型列表响应超过/)
    } else if (scenario === 'within-budget') {
      assert.equal(response.status, 200)
      assert.deepEqual((body.data || body).models, ['local-model'], 'Reasonably slow catalogs still succeed')
    } else {
      assert.equal(response.status, 504, `${scenario}: timeout must be typed HTTP 504; elapsed=${Math.round(elapsed)}ms`)
      assert.equal(body.error?.code || body.code, 'model_fetch_timeout')
      assert.ok(elapsed < 11500, `${scenario}: return before the external 15s deadline`)
      await delay(250)
      assert.ok(canceled.has(scenario), `${scenario}: timeout must close the upstream response`)
    }
    assert.equal(child.exitCode, null, 'Model fetch must not terminate the gateway')
    console.log(`PASS ${scenario}: HTTP ${response.status}, ${Math.round(elapsed)}ms; management reads available`)
  }
} catch (error) {
  console.error('Fixture gateway diagnostics:', output.replace(/https?:\/\/\S+/g, '[url]'))
  throw error
} finally {
  child.kill(); await Promise.race([exited, delay(5000)])
  if (child.exitCode === null) child.kill('SIGKILL')
  for (const socket of upstreamSockets) socket.destroy()
  await new Promise(resolve => upstream.close(resolve))
  const resolved = path.resolve(directory)
  assert.equal(path.dirname(resolved), path.resolve(os.tmpdir()))
  assert.ok(path.basename(resolved).startsWith('agent2api-model-budget-'))
  await rm(resolved, { recursive: true, force: true })
}
