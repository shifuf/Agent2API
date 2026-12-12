// Specialized public routing groups through an isolated gateway and local upstream.
// Usage: node scripts/test-group-specialized-routing.mjs <agent2api-server>
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { access, mkdtemp, writeFile } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const executable = path.resolve(process.argv[2])
await access(executable)
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-specialized-routing-'))
const adminKey = 'isolated-specialized-routing-admin'
const calls = [], requests = [], passed = [], failed = [], sockets = new Set()
let gateway, gatewayExit, base, output = ''

const upstream = http.createServer(async (request, response) => {
  const chunks = []
  for await (const chunk of request) chunks.push(chunk)
  const body = JSON.parse(Buffer.concat(chunks).toString() || '{}')
  calls.push({ method: request.method, path: request.url, body, authorization: request.headers.authorization })
  let result
  if (request.url.endsWith('/embeddings')) result = {
    object: 'list', model: body.model, data: [{ object: 'embedding', index: 0, embedding: [0.25, 0.75] }],
    usage: { prompt_tokens: 1, total_tokens: 1 },
  }
  if (request.url.endsWith('/rerank')) result = {
    model: body.model, results: [{ index: 0, relevance_score: 0.9 }], usage: { total_tokens: 1 },
  }
  if (request.url.endsWith('/decisions')) result = {
    model: body.model, answers: [{ name: 'relevant', type: 'predicate', probability: 0.9 }],
    usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
  }
  response.writeHead(result ? 200 : 404, { 'Content-Type': 'application/json' })
  response.end(JSON.stringify(result || { error: { message: 'Unexpected upstream endpoint' } }))
})
upstream.on('connection', socket => {
  sockets.add(socket)
  socket.on('error', () => {})
  socket.once('close', () => sockets.delete(socket))
})
upstream.listen(0, '127.0.0.1')
await once(upstream, 'listening')

async function request(endpoint, body, method = body === undefined ? 'GET' : 'POST', key = adminKey) {
  const response = await fetch(base + endpoint, { method,
    headers: { Authorization: `Bearer ${key}`, 'Content-Type': 'application/json' },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(20000) })
  const text = await response.text()
  let value
  try { value = JSON.parse(text) } catch { value = text }
  const result = { status: response.status,
    body: value?.success === true && Object.hasOwn(value, 'data') ? value.data : value }
  if (endpoint.startsWith('/v1/')) requests.push({ endpoint, request: body, result })
  return result
}
async function ok(...args) {
  const result = await request(...args)
  assert.equal(result.status, 200, `${args[0]} ${JSON.stringify(result.body)}`)
  return result.body
}
async function saveGroup(group) {
  const profiles = await ok('/api/routing/groups')
  await ok('/api/routing/groups', { id: group.id, group, revision: profiles.newRevision }, 'PUT')
}

const cases = [
  { protocol: 'embeddings', kind: 'embedding', wire: 'wire-embedding', body: { input: ['hello'], encoding_format: 'float' } },
  { protocol: 'rerank', kind: 'rerank', wire: 'wire-rerank', body: { query: 'hello', documents: ['hello', 'world'], top_n: 1 } },
  { protocol: 'decisions', kind: 'decision', wire: 'wire-decision', body: { input: 'hello',
    questions: [{ name: 'relevant', type: 'predicate', instructions: 'Is this relevant?' }] } },
]

try {
  const reserve = http.createServer()
  reserve.listen(0, '127.0.0.1')
  await once(reserve, 'listening')
  const port = reserve.address().port
  await new Promise(resolve => reserve.close(resolve))
  base = `http://127.0.0.1:${port}`
  const env = { ...process.env, AGENT2API_PROXY_HOME: directory, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
    AGENT2API_PROXY_API_KEY: adminKey, AGENT2API_ACCOUNT_KEY: '5'.repeat(64), AGENT2API_SELF_UPDATE: '0',
    AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '' }
  for (const key of ['HTTP_PROXY', 'HTTPS_PROXY', 'ALL_PROXY', 'http_proxy', 'https_proxy', 'all_proxy']) delete env[key]
  gateway = spawn(executable, [], { cwd: directory, env, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] })
  gatewayExit = once(gateway, 'exit')
  for (const stream of [gateway.stdout, gateway.stderr]) stream.on('data', chunk => { output = (output + chunk).slice(-160000) })
  const deadline = Date.now() + 45000
  while (true) {
    if (gateway.exitCode !== null) throw Error(`Gateway exited ${gateway.exitCode}: ${output}`)
    try { await ok('/api/routing/groups'); break } catch (error) { if (Date.now() > deadline) throw error; await delay(30) }
  }
  const current = await ok('/api/routing/errors')
  await ok('/api/routing/errors', { settings: { ...current.defaults,
    resends: 0, switches: 0, intervalSeconds: 0, sink: false, breaker: false, backoff: false }, revision: current.revision }, 'PUT')

  for (const item of cases) {
    const name = `${item.protocol} public alias preserves nested group, selected account and Key restrictions`
    try {
      const prefix = item.kind
      const publicModel = `public/${prefix}`
      const created = await ok('/api/custom-providers', { name: prefix, protocol: item.protocol,
        baseUrl: `http://127.0.0.1:${upstream.address().port}/${prefix}/v1`,
        keyGroups: [{ id: 'main', name: 'Main', apiKeys: [`${prefix}-excluded`, `${prefix}-selected`],
          models: [item.wire], enabled: true }] })
      assert.equal(created.accounts.length, 2)
      const [excluded, selected] = created.accounts
      await ok('/api/custom-providers/models', { providerId: created.provider.id,
        models: [{ id: item.wire, enabled: true, protocol: item.protocol }], mappings: [] })
      const childId = `${prefix}-child`
      const parentId = `${prefix}-parent`
      await saveGroup({ id: childId, name: childId, model: `nested/${prefix}`, kind: item.kind,
        enabled: true, strategy: 'order', sticky: 'off', members: [{ id: 'leaf', provider: created.provider.id,
          model: item.wire, included: true, accounts: [selected.id], accountScope: 'selected' }] })
      await saveGroup({ id: parentId, name: parentId, model: publicModel, kind: item.kind,
        enabled: true, strategy: 'order', sticky: 'off', members: [{ id: 'nested', group: childId,
          provider: '', model: '', included: true, accounts: [], accountScope: 'all' }] })
      const scopedKey = `${prefix}-scoped-key`
      await ok('/api/keys', { name: scopedKey, key: scopedKey, allowedProviders: [created.provider.id],
        allowedModels: [publicModel], allowedAccounts: [selected.id], allowedRoutingGroups: [parentId] })
      const before = calls.length
      const body = { model: publicModel, ...item.body }
      const result = await request(`/v1/${item.protocol}`, body, 'POST', scopedKey)
      assert.equal(result.status, 200, JSON.stringify(result.body))
      assert.equal(result.body.model, publicModel)
      assert.equal(calls.length, before + 1, JSON.stringify(calls.slice(before)))
      const call = calls.at(-1)
      assert.equal(call.method, 'POST')
      assert.equal(call.path, `/${prefix}/v1/${item.protocol}`)
      assert.equal(call.body.model, item.wire)
      assert.equal(call.authorization, `Bearer ${prefix}-selected`)
      for (const [key, value] of Object.entries(item.body)) assert.deepEqual(call.body[key], value, key)

      const wrongAccountKey = `${prefix}-wrong-account-key`
      await ok('/api/keys', { name: wrongAccountKey, key: wrongAccountKey, allowedProviders: [created.provider.id],
        allowedModels: [publicModel], allowedAccounts: [excluded.id], allowedRoutingGroups: [parentId] })
      const wrongGroupKey = `${prefix}-wrong-group-key`
      await ok('/api/keys', { name: wrongGroupKey, key: wrongGroupKey, allowedProviders: [created.provider.id],
        allowedModels: [], allowedAccounts: [selected.id], allowedRoutingGroups: [childId] })
      const sent = calls.length
      for (const key of [wrongAccountKey, wrongGroupKey]) {
        const denied = await request(`/v1/${item.protocol}`, body, 'POST', key)
        assert(denied.status >= 400, `${key} ${JSON.stringify(denied)}`)
        assert.equal(calls.length, sent, 'a denied Key must not reach the upstream')
      }
      passed.push(name)
      console.log(`PASS ${name}`)
    } catch (error) {
      failed.push({ name, error: error.stack })
      console.error(`FAIL ${name}: ${error.message}`)
    }
  }
  if (failed.length) process.exitCode = 1
} catch (error) {
  failed.push({ name: 'fixture', error: error.stack })
  console.error(error)
  process.exitCode = 1
} finally {
  await writeFile(path.join(directory, 'results.json'), JSON.stringify({ passed, failed, calls, requests }, null, 2))
  await writeFile(path.join(directory, 'server.log'), output)
  if (gateway?.exitCode === null) gateway.kill()
  if (gatewayExit) await Promise.race([gatewayExit, delay(5000)])
  for (const socket of sockets) socket.destroy()
  upstream.closeAllConnections()
  await new Promise(resolve => upstream.close(resolve))
  console.log(`Evidence ${directory}`)
}
