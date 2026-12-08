import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, writeFile } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { createFixturePanelSession } from './fixtures/panel-session.mjs'

// Actual server, temporary database, synthetic credentials, no Xingchi calls.
const executable = path.resolve(process.argv[2])
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-request-plugins-'))
const reserve = http.createServer().listen(0, '127.0.0.1')
await once(reserve, 'listening')
const port = reserve.address().port
await new Promise(resolve => reserve.close(resolve))
const base = `http://127.0.0.1:${port}`
const key = randomUUID()
const endpoint = '/api/request-plugins/xingchi-session-handoff'
const secret = 'isolated-xingchi-account-secret'
const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^(AGENT2API_|WORKBUDDY_)/i.test(name)))
Object.assign(env, { AGENT2API_PROXY_HOME: directory, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
  AGENT2API_PROXY_API_KEY: key, AGENT2API_ACCOUNT_KEY: '5'.repeat(64), AGENT2API_SELF_UPDATE: '0',
  AGENT2API_WINDOWS_UPDATE: '0', AGENT2API_CAPTCHA_ENABLED: '0' })
let child, exited, output = '', session
const checks = []
async function start() {
  child = spawn(executable, [], { cwd: directory, env, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] })
  exited = once(child, 'exit')
  for (const stream of [child.stdout, child.stderr]) stream.on('data', chunk => { output = (output + chunk).slice(-150000) })
  for (let attempt = 0; attempt < 120; attempt++) {
    assert.equal(child.exitCode, null, 'isolated server exited')
    try { if ((await fetch(base + '/health', { signal: AbortSignal.timeout(1000) })).ok) return } catch {}
    await delay(150)
  }
  throw new Error('isolated server did not become healthy')
}
async function stop() {
  if (child?.exitCode === null) child.kill()
  if (exited) await Promise.race([exited, delay(8000).then(() => { if (child.exitCode === null) child.kill('SIGKILL') })])
}
async function api(url, method = 'GET', body, expected = 200, headers) {
  const response = await fetch(base + url, { method,
    headers: { 'content-type': 'application/json', ...(headers ?? { 'x-panel-token': session.accessToken }) },
    body: body === undefined ? undefined : JSON.stringify(body), signal: AbortSignal.timeout(20000) })
  const json = await response.json()
  assert.equal(response.status, expected, `${method} ${url}: ${JSON.stringify(json)}`)
  return json.success === true ? json.data : json
}
try {
  await start()
  session = await createFixturePanelSession(base, { username: 'request-plugin-admin', ['pass' + 'word']: randomUUID() + '!Aa' })
  const descriptor = (await api('/api/request-plugins')).plugins.find(plugin => plugin.id === 'xingchi-session-handoff')
  assert.equal(descriptor.runtime, 'host'); assert.equal(descriptor.enabled, false)
  let view = await api(endpoint)
  assert.equal(view.config.enabled, false); assert.deepEqual(view.config.accountIds, []); assert.equal(view.config.maxAttempts, 1)
  checks.push('plugin defaults off and reports host runtime')
  for (const headers of [{}, { authorization: `Bearer ${key}` }]) {
    const expected = Object.hasOwn(headers, 'authorization') ? 403 : 401
    await api(endpoint, 'GET', undefined, expected, headers)
    await api(endpoint, 'PUT', { config: view.config, revision: view.revision }, expected, headers)
  }
  checks.push('anonymous and gateway keys cannot configure plugin')
  const providers = []
  for (const [name, baseUrl, protocol] of [
    ['Selected Xingchi', 'https://api.xingchiapi.com/v1', 'responses'],
    ['Unselected Xingchi', 'https://api.xingchiapi.com/v1', 'responses'],
    ['Wrong endpoint', 'https://example.invalid/v1', 'responses'],
    ['Wrong protocol', 'https://api.xingchiapi.com/v1', 'chat_completions'],
    ['Suffixed Xingchi', 'https://api.xingchiapi.com/v1', 'responses'],
  ]) {
    const created = await api('/api/custom-providers', 'POST', { name, baseUrl, protocol,
      ...(name === 'Suffixed Xingchi' ? { urlSuffix: '?beta=true' } : {}),
      keyGroups: [{ id: 'keys', name: 'Named keys', enabled: true, apiKeys: [secret + '-' + providers.length], models: ['wire'] }] })
    providers.push(created.provider.id)
  }
  const configured = (await api('/api/custom-providers')).providers
  const account = id => configured.find(provider => provider.id === id).keyGroups[0].accountIds[0]
  view = await api(endpoint)
  assert.deepEqual(new Set(view.accounts.map(item => item.id)), new Set(providers.slice(0, 2).map(account)))
  assert.ok(!JSON.stringify(view).includes(secret))
  checks.push('only actual Xingchi Responses accounts are listed without secrets')
  await api(`/api/accounts/${account(providers[1])}`, 'PATCH', { baseUrl: 'https://example.invalid/v1' })
  await api(`/api/accounts/${account(providers[2])}`, 'PATCH', { baseUrl: 'https://api.xingchiapi.com/v1' })
  view = await api(endpoint)
  assert.deepEqual(new Set(view.accounts.map(item => item.id)), new Set([account(providers[0]), account(providers[2])]))
  checks.push('account overrides in both directions and URL suffix match actual runtime eligibility')
  const saved = { enabled: true, accountIds: [account(providers[0])], headerName: 'session_id', maxAttempts: 1 }
  for (const invalid of [
    { ...saved, accountIds: [account(providers[1])] }, { ...saved, accountIds: [] },
    { ...saved, headerName: 'authorization' }, { ...saved, maxAttempts: 2 }, { ...saved, surprise: true },
  ]) await api(endpoint, 'PUT', { config: invalid, revision: view.revision }, 400)
  assert.equal((await api(endpoint)).revision, view.revision)
  checks.push('invalid channel, empty selection, credential header, excess retries and unknown fields rejected atomically')
  const originalRevision = view.revision
  view = await api(endpoint, 'PUT', { config: saved, revision: originalRevision })
  assert.deepEqual(view.config, saved)
  await api(endpoint, 'PUT', { config: { ...saved, enabled: false }, revision: originalRevision }, 409)
  assert.deepEqual((await api(endpoint)).config, saved)
  checks.push('selected account saved; stale configuration cannot overwrite it')
  await stop(); await start()
  assert.deepEqual((await api(endpoint)).config, saved)
  checks.push('configuration and administrator session survive real server restart')
  view = await api(endpoint)
  assert.equal((await api(endpoint, 'PUT', { config: { ...saved, enabled: false }, revision: view.revision })).config.enabled, false)
  checks.push('plugin can be disabled explicitly')
  console.log(`PASS request plugin HTTP ${checks.length}/${checks.length}: ${checks.join('; ')}`)
} catch (error) { console.error(error.stack); process.exitCode = 1 }
finally {
  await stop()
  await writeFile(path.join(directory, 'server.log'), output)
  await writeFile(path.join(directory, 'result.json'), JSON.stringify({ passed: !process.exitCode, checks }, null, 2))
  console.log(`Evidence: ${directory}`)
}
