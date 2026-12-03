// Regression: the default 503 account cooldown must not delay a healthy route.
// Run against a real isolated gateway; no retry or protection settings are changed.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, writeFile } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const executable = path.resolve(process.argv[2])
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-default-failover-'))
const key = 'isolated-default-failover-admin'
const calls = []
let output = '', child, exited
const upstream = http.createServer(async (request, response) => {
  for await (const _ of request) { /* consume */ }
  const channel = String(request.headers.authorization).includes('channel-a-') ? 'A' : 'B'
  calls.push({ channel, at: Date.now() })
  if (channel === 'A') {
    response.writeHead(503, { 'Content-Type': 'application/json' })
    response.end(JSON.stringify({ error: { message: 'isolated A unavailable', type: 'server_error' } }))
  } else {
    response.writeHead(200, { 'Content-Type': 'text/event-stream' })
    response.end(`data: ${JSON.stringify({ choices: [{ index: 0, delta: { content: 'healthy B' }, finish_reason: 'stop' }] })}\n\ndata: [DONE]\n\n`)
  }
})
upstream.listen(0, '127.0.0.1'); await once(upstream, 'listening')
const reserve = http.createServer(); reserve.listen(0, '127.0.0.1'); await once(reserve, 'listening')
const port = reserve.address().port; await new Promise(resolve => reserve.close(resolve))
const base = `http://127.0.0.1:${port}`
async function request(endpoint, body, method = body === undefined ? 'GET' : 'POST', signal) {
  const response = await fetch(base + endpoint, { method, headers: { Authorization: `Bearer ${key}`, 'Content-Type': 'application/json' },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: signal || AbortSignal.timeout(15000) })
  const json = await response.json()
  return { status: response.status, body: json.success === true ? json.data : json }
}
async function ok(...args) { const result = await request(...args); assert.equal(result.status, 200, `${args[0]}: ${JSON.stringify(result.body)}`); return result.body }
try {
  const env = { ...process.env, AGENT2API_PROXY_HOME: directory, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
    AGENT2API_PROXY_API_KEY: key, AGENT2API_ACCOUNT_KEY: '7'.repeat(64), AGENT2API_SELF_UPDATE: '0',
    AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '' }
  for (const name of ['HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY', 'http_proxy', 'https_proxy', 'all_proxy']) delete env[name]
  child = spawn(executable, [], { cwd: directory, env, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] })
  exited = once(child, 'exit')
  for (const stream of [child.stdout, child.stderr]) stream.on('data', data => { output = (output + data).slice(-160000) })
  let ready = false
  for (let index = 0; index < 120; index++) { try { await ok('/api/routing/groups'); ready = true; break } catch {} await delay(250) }
  assert(ready, 'gateway started')
  const original = await ok('/api/routing/errors')
  const members = []
  for (const channel of ['a', 'b']) {
    const created = await ok('/api/custom-providers', { name: `Default channel ${channel}`, protocol: 'chat_completions',
      baseUrl: `http://127.0.0.1:${upstream.address().port}/v1`, keyGroups: [{ id: 'keys', name: 'Keys', enabled: true, models: ['gpt-4.1'],
        apiKeys: channel === 'a' ? ['channel-a-one', 'channel-a-two', 'channel-a-three'] : ['channel-b-one'] }] })
    members.push({ id: channel, provider: created.provider.id, model: 'gpt-4.1', accountScope: 'all', accounts: [], included: true })
  }
  const group = { id: 'default-failover', name: 'Default failover', model: 'group/default-failover', strategy: 'order', sticky: 'session', members, patience: -1, context: 0 }
  const routing = await ok('/api/routing/groups')
  await ok('/api/routing/groups', { id: group.id, group, revision: routing.newRevision }, 'PUT')
  const started = Date.now()
  const abort = new AbortController()
  const pending = request('/v1/chat/completions', { model: group.model, messages: [{ role: 'user', content: 'default failover fixture' }] }, 'POST', abort.signal)
  let timer
  let result
  try {
    result = await Promise.race([pending, new Promise((_, reject) => { timer = setTimeout(() => reject(new Error('Healthy B was not attempted within 12s; failed A cooldown must not delay an eligible candidate')), 12000) })])
  } finally { clearTimeout(timer); abort.abort(); await pending.catch(() => {}) }
  assert.equal(result.status, 200); assert.equal(result.body.choices[0].message.content, 'healthy B')
  assert.deepEqual(calls.map(call => call.channel), ['A', 'A', 'B'], 'two real failures freeze all three A Keys, then the healthy candidate responds')
  const health = await ok(`/api/routing/health?model=${encodeURIComponent(group.model)}`)
  assert.equal(health.entries.length, 1); assert.equal(health.entries[0].memberId, 'a'); assert.equal(health.entries[0].failures, 2)
  const frozenCalls = calls.length
  assert.equal((await request('/v1/chat/completions', { model: group.model, messages: [{ role: 'user', content: 'frozen A is skipped' }] })).status, 200)
  assert.deepEqual(calls.slice(frozenCalls).map(call => call.channel), ['B'])
  const current = await ok('/api/routing/errors')
  assert.equal(current.revision, original.revision, 'default policy is not rewritten by the fixture')
  assert.deepEqual(current.settings, original.settings)
  console.log(`PASS default 503 policy keeps account cooldown and switches through A,A,B in ${Date.now() - started}ms; two-failure freeze retained`)
} catch (error) { console.error(error.stack); process.exitCode = 1 }
finally {
  await writeFile(path.join(directory, 'server.log'), output)
  await writeFile(path.join(directory, 'calls.json'), JSON.stringify(calls, null, 2))
  if (child?.exitCode === null) child.kill()
  if (exited) await Promise.race([exited, delay(5000)])
  upstream.closeAllConnections(); await new Promise(resolve => upstream.close(resolve))
  console.log(`Evidence: ${directory}`)
}
