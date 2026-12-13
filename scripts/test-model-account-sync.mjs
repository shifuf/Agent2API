// Run with a headless binary. The gateway data and upstream are isolated locally.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { access, mkdtemp, rm } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const executable = path.resolve(process.argv[2])
await access(executable)
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-model-account-sync-'))
const adminKey = 'model-account-sync-local-admin'
let upstreamModels = ['old-model', 'NEW-model']
let upstreamStatus = 200
let releaseFetch
let fetchStarted
const upstream = http.createServer(async (request, response) => {
  const key = String(request.headers.authorization || '').replace(/^Bearer /, '')
  if (request.method === 'GET') {
    fetchStarted?.()
    if (releaseFetch) await releaseFetch
    response.writeHead(upstreamStatus, { 'Content-Type': 'application/json' })
    response.end(JSON.stringify(upstreamStatus === 200
      ? { data: upstreamModels.map(id => ({ id, object: 'model' })) }
      : { error: { message: 'temporary upstream failure' } }))
    return
  }
  const chunks = []
  for await (const chunk of request) chunks.push(chunk)
  const body = JSON.parse(Buffer.concat(chunks).toString())
  if (body.stream) {
    response.writeHead(200, { 'Content-Type': 'text/event-stream' })
    response.end(`data: ${JSON.stringify({ id: 'sync-chat', object: 'chat.completion.chunk', model: body.model,
      choices: [{ index: 0, delta: { role: 'assistant', content: `${key}/${body.model}` }, finish_reason: null }] })}\n\n`
      + `data: ${JSON.stringify({ id: 'sync-chat', object: 'chat.completion.chunk', model: body.model,
        choices: [{ index: 0, delta: {}, finish_reason: 'stop' }],
        usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } })}\n\ndata: [DONE]\n\n`)
    return
  }
  response.writeHead(200, { 'Content-Type': 'application/json' })
  response.end(JSON.stringify({ id: 'sync-chat', object: 'chat.completion', model: body.model,
    choices: [{ index: 0, message: { role: 'assistant', content: `${key}/${body.model}` }, finish_reason: 'stop' }],
    usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } }))
})
upstream.listen(0, '127.0.0.1')
await once(upstream, 'listening')
const upstreamUrl = `http://127.0.0.1:${upstream.address().port}/v1`
const reservation = http.createServer()
reservation.listen(0, '127.0.0.1')
await once(reservation, 'listening')
const port = reservation.address().port
await new Promise(resolve => reservation.close(resolve))
const base = `http://127.0.0.1:${port}`
let gateway
let gatewayExit
let output = ''

async function request(endpoint, body, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(base + endpoint, { method,
    headers: { Authorization: `Bearer ${adminKey}`, 'Content-Type': 'application/json' },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(20000) })
  const value = await response.json()
  return { status: response.status, body: value.success === true && Object.hasOwn(value, 'data') ? value.data : value }
}

async function ok(...arguments_) {
  const result = await request(...arguments_)
  assert.equal(result.status, 200, `${arguments_[0]} ${JSON.stringify(result.body)}`)
  return result.body
}

async function startGateway() {
  gateway = spawn(executable, [], { windowsHide: true, cwd: directory,
    env: { ...process.env, AGENT2API_PROXY_HOME: directory, WORKBUDDY_PROXY_HOME: directory,
      AGENT2API_PROXY_PORT: String(port), AGENT2API_HOST: '127.0.0.1', AGENT2API_SELF_UPDATE: '0',
      AGENT2API_PROXY_API_KEY: adminKey, AGENT2API_ACCOUNT_KEY: '6'.repeat(64),
      AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '' },
    stdio: ['ignore', 'pipe', 'pipe'] })
  gateway.stdout.on('data', chunk => { output = (output + chunk).slice(-20000) })
  gateway.stderr.on('data', chunk => { output = (output + chunk).slice(-20000) })
  gatewayExit = once(gateway, 'exit')
  for (let attempt = 0; attempt < 120; attempt++) {
    assert.equal(gateway.exitCode, null, 'Gateway exited before readiness')
    try { await ok('/health'); return } catch {}
    await delay(250)
  }
  throw new Error('Gateway readiness timeout')
}

async function stopGateway() {
  if (gateway && gateway.exitCode === null) gateway.kill()
  if (gatewayExit) await gatewayExit
}

async function channel(provider) {
  return (await ok('/api/custom-providers')).providers.find(item => item.id === provider)
}

async function account(provider, id) {
  const current = await channel(provider)
  return current.keyGroups.flatMap(group => group.keys).find(key => key.accountId === id)
}

try {
  await startGateway()
  const created = await ok('/api/custom-providers', { name: 'Sync source', baseUrl: upstreamUrl,
    protocol: 'chat_completions', keyGroups: [{ id: 'shared', name: 'Shared group', enabled: true,
      models: ['old-model', 'sibling-model'], keyEntries: [
        { apiKey: 'source-key', name: 'Source', models: ['old-model'] },
        { apiKey: 'sibling-key', name: 'Sibling', models: ['sibling-model'] },
      ] }] })
  const provider = created.provider.id
  const first = created.accounts.find(item => item.name === 'Source').id
  const sibling = created.accounts.find(item => item.name === 'Sibling').id
  const beforeSibling = await account(provider, sibling)
  const fetchResult = await ok('/api/custom-providers/fetch-models', { providerId: provider })
  assert.deepEqual((await account(provider, first)).models, ['old-model', 'NEW-model'],
    'Fetching models in model management must synchronize the actual source account')
  assert.equal(fetchResult.accountId, first)
  assert.deepEqual(await account(provider, sibling), beforeSibling, 'Each Key retains its own model selection')
  assert.deepEqual((await channel(provider)).models.map(item => item.id).sort(), ['old-model', 'sibling-model'],
    'Upstream discovery still waits for explicit catalog import')
  assert.deepEqual((await ok('/v1/models')).data, [])
  assert.ok(!JSON.stringify(fetchResult).includes('source-key'))
  const again = await ok('/api/custom-providers/fetch-models', { providerId: provider })
  assert.equal(again.accountModelsUpdated, 0, 'Repeated discovery is idempotent')

  const source = await channel(provider)
  await ok('/api/custom-providers/models', { providerId: provider,
    models: [...source.models, { id: 'NEW-model', enabled: true }], mappings: source.mappings })
  const catalog = await ok('/api/routing/groups')
  await ok('/api/routing/groups', { id: 'new-public', revision: catalog.newRevision,
    group: { id: 'new-public', model: 'new-public', name: 'New model', enabled: true,
      strategy: 'order', sticky: 'off', members: [{ id: 'source-member', provider, model: 'NEW-model',
        included: true, accountScope: 'all', accounts: [] }] } }, 'PUT')
  const preview = await ok('/api/routing/preview', { model: 'new-public' })
  assert.deepEqual(preview.queue.ordered.map(item => item.id), [first])
  const chat = await ok('/v1/chat/completions', { model: 'new-public', stream: false,
    messages: [{ role: 'user', content: 'ping' }] })
  assert.equal(chat.choices[0].message.content, 'source-key/NEW-model')
  await stopGateway()
  await startGateway()
  assert.deepEqual((await account(provider, first)).models, ['old-model', 'NEW-model'], 'Synchronization persists after restart')
  assert.deepEqual((await ok('/api/routing/preview', { model: 'new-public' })).queue.ordered.map(item => item.id), [first])

  upstreamModels = ['old-model', 'NEW-model', 'pending-model']
  await ok('/api/custom-providers/fetch-models', { providerId: provider, accountId: sibling,
    baseUrl: upstreamUrl, protocol: 'chat_completions' })
  assert.deepEqual(await account(provider, sibling), beforeSibling, 'Draft Key-group discovery keeps tentative selections local')
  const beforeFailure = await account(provider, first)
  upstreamStatus = 503
  assert.equal((await request('/api/custom-providers/fetch-models', { providerId: provider })).status, 502)
  assert.deepEqual(await account(provider, first), beforeFailure, 'Upstream failure preserves the saved model selection')
  upstreamStatus = 200
  let release
  releaseFetch = new Promise(resolve => { release = resolve })
  const started = new Promise(resolve => { fetchStarted = resolve })
  const pending = request('/api/custom-providers/fetch-models', { providerId: provider })
  await started
  await ok(`/api/accounts/${first}`, { apiKey: 'replacement-key' }, 'PATCH')
  release()
  const stale = await pending
  assert.equal(stale.status, 409, 'An in-flight discovery cannot update a rotated credential')
  assert.deepEqual((await account(provider, first)).models, beforeFailure.models)
  releaseFetch = undefined
  fetchStarted = undefined
  console.log('PASS model management/account synchronization, isolated Key scopes, explicit catalog import, route preview, forwarding, restart persistence, idempotency, draft isolation, upstream failure and stale credential protection')
} catch (error) {
  console.error(output)
  throw error
} finally {
  await stopGateway()
  upstream.closeAllConnections()
  await new Promise(resolve => upstream.close(resolve))
  assert.equal(path.dirname(directory), os.tmpdir())
  await rm(directory, { recursive: true, force: true })
}
