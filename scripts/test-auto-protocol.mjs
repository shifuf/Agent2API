// Runtime protocol selection through an isolated gateway and local HTTP upstream.
// Usage: node scripts/test-auto-protocol.mjs <agent2api-server> [scenario substring]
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
const filter = process.argv[3] || ''
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-auto-protocol-'))
const adminKey = 'isolated-auto-protocol-admin'
const wireModel = 'gpt-6.1-sol'
const modes = new Map(), calls = [], passed = [], failed = [], sockets = new Set()
const proxyCalls = [], proxyServers = [], requestRecords = []
let gateway, gatewayExit, base, output = ''
let serial = 0
const frame = value => `data: ${JSON.stringify(value)}\n\n`

const upstream = http.createServer(async (request, response) => {
  const chunks = []
  for await (const chunk of request) chunks.push(chunk)
  const body = JSON.parse(Buffer.concat(chunks).toString() || '{}')
  const id = request.url.split('/')[1]
  if (request.method !== 'POST') {
    response.writeHead(200, { 'Content-Type': 'application/json' })
    response.end(JSON.stringify({ data: [{ id: wireModel, supported_endpoints: ['chat_completions', 'responses'] }] }))
    return
  }
  const protocol = request.url.includes('/responses') ? 'responses' : request.url.includes('/messages')
    ? 'anthropic' : request.url.includes(':streamGenerateContent') ? 'gemini' : 'chat_completions'
  calls.push({ id, protocol, url: request.url, body, authorization: request.headers.authorization,
    apiKey: request.headers['x-api-key'], customHeader: request.headers['x-fixture-channel'] })
  const mode = modes.get(id) || {}
  const key = String(request.headers.authorization || request.headers['x-api-key'] || request.headers['x-goog-api-key'] || '').replace('Bearer ', '')
  const success = mode.secondAccount && key.endsWith('-second') ? 'chat_completions' : mode.success
  if (mode.reset && protocol === mode.initial) { request.socket.destroy(); return }
  if (protocol !== success) {
    if (mode.rejectDelay) await delay(mode.rejectDelay)
    if (response.destroyed) return
    const status = mode.statusByProtocol?.[protocol] || mode.status || 503
    response.writeHead(status, { 'Content-Type': 'application/json' })
    response.end(JSON.stringify({ error: { message: (mode.message || `No available channel for model ${wireModel}`)
      + (mode.protocolMessage ? ` (${protocol})` : ''),
      ...(Object.hasOwn(mode, 'code') ? { code: mode.code } : {}), ...(mode.type ? { type: mode.type } : {}) } }))
    return
  }
  if (protocol === 'chat_completions' && body.stream !== true) {
    response.writeHead(200, { 'Content-Type': 'application/json' })
    response.end(JSON.stringify({ id: 'auto-json', object: 'chat.completion', model: wireModel,
      choices: [{ index: 0, message: { role: 'assistant', content: 'protocol-ok' }, finish_reason: 'stop' }],
      usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } }))
    return
  }
  response.writeHead(200, { 'Content-Type': 'text/event-stream' })
  if (protocol === 'responses') {
    response.write(frame({ type: 'response.output_text.delta', delta: 'protocol-ok' }))
    response.end(frame({ type: 'response.completed', response: { id: 'auto-response', model: wireModel,
      status: 'completed', output: [{ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'protocol-ok' }] }],
      usage: { input_tokens: 1, output_tokens: 1 } } }))
  } else if (protocol === 'anthropic') {
    response.write(frame({ type: 'message_start', message: { id: 'auto-message', role: 'assistant', model: wireModel,
      usage: { input_tokens: 1 } } }))
    response.write(frame({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'protocol-ok' } }))
    response.write(frame({ type: 'message_delta', delta: { stop_reason: 'end_turn' }, usage: { output_tokens: 1 } }))
    response.end(frame({ type: 'message_stop' }))
  } else if (protocol === 'gemini') {
    response.end(frame({ candidates: [{ content: { role: 'model', parts: [{ text: 'protocol-ok' }] }, finishReason: 'STOP' }],
      usageMetadata: { promptTokenCount: 1, candidatesTokenCount: 1, totalTokenCount: 2 } }))
  } else {
    response.write(frame({ id: 'auto-chat', model: wireModel, choices: [{ index: 0, delta: { content: 'protocol-ok' }, finish_reason: null }] }))
    if (mode.partial) { await delay(50); response.end(); return }
    response.end(frame({ choices: [{ index: 0, delta: {}, finish_reason: 'stop' }],
      usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } }) + 'data: [DONE]\n\n')
  }
})
upstream.on('connection', socket => {
  sockets.add(socket)
  socket.on('error', () => {})
  socket.once('close', () => sockets.delete(socket))
})
upstream.listen(0, '127.0.0.1')
await once(upstream, 'listening')

async function request(endpoint, body, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(base + endpoint, { method,
    headers: { Authorization: `Bearer ${adminKey}`, 'Content-Type': 'application/json' },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(20000) })
  const text = await response.text()
  let value
  try { value = JSON.parse(text) } catch { value = text }
  return { status: response.status, body: value?.success === true && Object.hasOwn(value, 'data') ? value.data : value }
}
async function ok(...args) {
  const result = await request(...args)
  assert.equal(result.status, 200, `${args[0]} ${JSON.stringify(result.body)}`)
  return result.body
}
async function policy(resends = 3, stop = false, ruleResends, switches = 0) {
  const current = await ok('/api/routing/errors')
  const settings = { ...current.defaults, resends, switches, intervalSeconds: 0, sink: false, breaker: false, backoff: false }
  if (stop) settings.rules.find(rule => rule.kind === 'transient').action = 'return_error'
  if (ruleResends !== undefined) settings.overrides = [{ ...settings.rules.find(rule => rule.kind === 'transient'),
    id: 'auto-protocol-rule', name: 'Automatic protocol retry', statuses: [503], resends: ruleResends, intervalSeconds: 0 }]
  await ok('/api/routing/errors', { settings, revision: current.revision }, 'PUT')
}
async function fixture(mode, options = {}) {
  const id = `case-${++serial}`
  modes.set(id, mode)
  const before = calls.length
  const created = await ok('/api/custom-providers', { name: id, protocol: options.protocol || 'chat_completions',
    ...(options.rotate ? { clientEmulation: 'opencode' } : {}),
    ...(options.omitAuto ? {} : { autoDetectProtocol: options.auto !== false }),
    baseUrl: `http://127.0.0.1:${upstream.address().port}/${id}/v1`,
    headers: { 'x-fixture-channel': id }, extraBody: { metadata: { fixture: id } },
    keyGroups: [{ id: 'main', name: 'Main', apiKeys: options.secondAccount ? [`${id}-key`, `${id}-second`] : [`${id}-key`],
      models: [wireModel], enabled: true }] })
  assert.equal(calls.length, before, 'saving a channel must not submit inference')
  if (options.modelProtocol) await ok('/api/custom-providers/models', { providerId: created.provider.id,
    models: [{ id: wireModel, enabled: true, protocol: options.modelProtocol }], mappings: [] })
  if (options.rotate) {
    const proxyIds = []
    for (let index = 0; index < 2; index++) {
      const proxy = http.createServer((request, response) => {
        const target = new URL(request.url)
        if (request.method === 'POST') proxyCalls.push({ id, index, url: request.url })
        const forwarded = http.request(target, { method: request.method, headers: { ...request.headers, host: target.host } }, upstreamResponse => {
          response.writeHead(upstreamResponse.statusCode, upstreamResponse.headers)
          upstreamResponse.pipe(response)
        })
        forwarded.on('error', error => { response.writeHead(502); response.end(error.message) })
        request.pipe(forwarded)
      })
      proxy.on('connection', socket => { sockets.add(socket); socket.on('error', () => {}); socket.once('close', () => sockets.delete(socket)) })
      proxy.listen(0, '127.0.0.1')
      await once(proxy, 'listening')
      proxyServers.push(proxy)
      const name = `${id}-proxy-${index}`
      const pool = await ok('/api/proxies/pool', { name, protocol: 'http', host: '127.0.0.1', port: proxy.address().port, enabled: true })
      proxyIds.push(pool.items.find(item => item.name === name).id)
    }
    await ok(`/api/accounts/${created.accounts[0].id}`, { proxy: { source: 'rotate', all: false, proxyIds } }, 'PATCH')
  }
  const profiles = await ok('/api/routing/groups')
  const group = { id, name: id, model: `auto/${id}`, kind: 'chat', enabled: true, strategy: 'order', sticky: options.sticky || 'auto',
    members: [{ id: 'member', provider: created.provider.id, model: wireModel, included: true, accounts: [], accountScope: 'all' }] }
  await ok('/api/routing/groups', { id, group, revision: profiles.newRevision }, 'PUT')
  return { id, model: group.model, provider: created.provider, account: created.accounts[0] }
}
async function inference(item, endpoint = '/v1/chat/completions', extra = {}) {
  const body = endpoint.includes(':generateContent') ? { contents: [{ role: 'user', parts: [{ text: 'hello' }] }], ...extra }
    : endpoint.endsWith('/responses') ? { model: item.model, input: 'hello', stream: false, ...extra }
    : { model: item.model, messages: [{ role: 'user', content: 'hello' }], stream: false,
      ...(endpoint.endsWith('/messages') ? { max_tokens: 32 } : {}), ...extra }
  return request(endpoint, body)
}
const sequence = item => calls.filter(call => call.id === item.id).map(call => call.protocol)
function onlyProtocol(item, protocol) {
  const attempts = sequence(item)
  assert(attempts.length > 0)
  assert(attempts.every(attempt => attempt === protocol), JSON.stringify(attempts))
}
async function scenario(name, action) {
  if (filter && !name.includes(filter)) return
  await policy()
  try { await action(); passed.push(name); console.log(`PASS ${name}`) }
  catch (error) { failed.push({ name, error: error.stack }); console.error(`FAIL ${name}: ${error.message}`) }
}

try {
  const reserve = http.createServer()
  reserve.listen(0, '127.0.0.1')
  await once(reserve, 'listening')
  const port = reserve.address().port
  await new Promise(resolve => reserve.close(resolve))
  base = `http://127.0.0.1:${port}`
  const env = { ...process.env, AGENT2API_PROXY_HOME: directory, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
    AGENT2API_PROXY_API_KEY: adminKey, AGENT2API_ACCOUNT_KEY: '4'.repeat(64), AGENT2API_SELF_UPDATE: '0',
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
  await scenario('AnyRouter Chat 503 selects Responses with the same credentials and model', async () => {
    const item = await fixture({ success: 'responses' })
    const result = await inference(item)
    assert.equal(result.status, 200, JSON.stringify(result.body))
    assert.equal(result.body.choices[0].message.content, 'protocol-ok')
    assert.equal(result.body.model, item.model)
    assert.deepEqual(sequence(item), ['chat_completions', 'responses'])
    for (const call of calls.filter(call => call.id === item.id)) {
      assert.equal(call.authorization, `Bearer ${item.id}-key`)
      assert.equal(call.customHeader, item.id)
      assert.equal(call.body.model, wireModel)
      assert.equal(call.body.metadata.fixture, item.id)
    }
  })
  await scenario('disabled automatic mode keeps the configured endpoint', async () => {
    const item = await fixture({ success: 'responses' }, { auto: false })
    assert.equal((await inference(item)).status, 503)
    onlyProtocol(item, 'chat_completions')
  })
  await scenario('explicit per model protocol remains authoritative', async () => {
    const item = await fixture({ success: 'responses' }, { modelProtocol: 'chat_completions' })
    assert.equal((await inference(item)).status, 503)
    onlyProtocol(item, 'chat_completions')
    const direct = await fixture({ success: 'responses' }, { modelProtocol: 'responses' })
    assert.equal((await inference(direct)).status, 200)
    assert.deepEqual(sequence(direct), ['responses'])
  })
  for (const [protocol, endpoint] of [['responses', '/v1/responses'], ['anthropic', '/v1/messages'], ['gemini', 'gemini']]) {
    await scenario(`${protocol} native client converts its original body for automatic Chat fallback`, async () => {
      const item = await fixture({ success: 'chat_completions' }, { protocol })
      const result = await inference(item, endpoint === 'gemini' ? `/v1beta/models/${item.model}:generateContent` : endpoint)
      assert.equal(result.status, 200, JSON.stringify(result.body))
      assert(JSON.stringify(result.body).includes('protocol-ok'))
      assert.deepEqual(sequence(item), [protocol, 'chat_completions'])
      const chatRequest = calls.filter(call => call.id === item.id)[1].body
      assert.equal(chatRequest.stream, true)
      assert(JSON.stringify(chatRequest.messages[0].content).includes('hello'))
    })
  }
  await scenario('rotating account proxy remains pinned across automatic protocol fallback', async () => {
    const item = await fixture({ success: 'responses' }, { rotate: true })
    const result = await inference(item)
    assert.equal(result.status, 200, JSON.stringify(result.body))
    assert.deepEqual(sequence(item), ['chat_completions', 'responses'])
    const exits = proxyCalls.filter(call => call.id === item.id)
    assert.equal(exits.length, 2)
    assert.equal(exits[0].index, exits[1].index)
  })
  await scenario('automatic fallback ending in 429 avoids artificial rotating proxy retries', async () => {
    const current = await ok('/api/routing/errors')
    const settings = structuredClone(current.settings)
    settings.overrides = settings.rules.filter(rule => ['rate_limit', 'quota'].includes(rule.kind)).map(rule => ({
      ...rule, id: `auto-protocol-${rule.kind}`, name: `Automatic protocol ${rule.kind}`,
      action: 'retry_then_switch', cooldown: 'none', resends: 3, intervalSeconds: 0,
    }))
    await ok('/api/routing/errors', { settings, revision: current.revision }, 'PUT')
    const item = await fixture({ success: 'none', statusByProtocol: { chat_completions: 503, responses: 429 } }, { rotate: true, sticky: 'off' })
    const result = await inference(item)
    assert.equal(result.status, 429, JSON.stringify(result.body))
    assert.deepEqual(sequence(item), ['chat_completions', 'responses'])
    const exits = proxyCalls.filter(call => call.id === item.id)
    assert.equal(exits.length, 2)
    assert.equal(exits[0].index, exits[1].index)
    let entry
    const deadline = Date.now() + 5000
    while (!entry) {
      const rows = await ok('/api/stats/requests?model=' + encodeURIComponent(item.model))
      entry = rows.entries.find(row => row.status === 429 && row.model === item.model)
      assert(Date.now() < deadline, 'terminal request record was not persisted')
      if (!entry) await delay(20)
    }
    const detail = await ok('/api/stats/requests/detail?id=' + encodeURIComponent(entry.id))
    requestRecords.push(detail)
    const retries = detail.attemptDetails.flatMap(attempt => attempt.retries)
    assert.equal(retries.length, 1, JSON.stringify(retries))
    assert(retries.every(retry => !retry.reason.includes('轮询换出口重试')), JSON.stringify(retries))
  })
  await scenario('generic invalid request type does not veto a clear endpoint rejection', async () => {
    const current = await ok('/api/routing/errors')
    const settings = structuredClone(current.settings)
    settings.overrides = [{ ...settings.rules.find(rule => rule.kind === 'unsupported'), id: 'wrong-endpoint',
      name: 'Wrong endpoint', statuses: [400], code: 'invalid_request_error', resends: 1, intervalSeconds: 0 }]
    await ok('/api/routing/errors', { settings, revision: current.revision }, 'PUT')
    for (const code of [undefined, null]) {
      const item = await fixture({ success: 'responses', status: 400, message: 'Model does not support this protocol',
        type: 'invalid_request_error', ...(code === null ? { code } : {}) })
      assert.equal((await inference(item)).status, 200)
      assert.deepEqual(sequence(item), ['chat_completions', 'responses'])
    }
  })
  await scenario('native server state forbids cross protocol conversion', async () => {
    const item = await fixture({ success: 'chat_completions' }, { protocol: 'responses' })
    const result = await inference(item, '/v1/responses', { previous_response_id: 'server-state-id' })
    assert.notEqual(result.status, 200)
    onlyProtocol(item, 'responses')
  })
  for (const [name, mode] of [
    ['authentication failure', { status: 401 }], ['rate limit', { status: 429 }],
    ['invalid input', { status: 400, message: 'invalid request field' }],
    ['content policy failure', { status: 503, code: 'content_policy_violation' }],
    ['ordinary transient failure', { status: 503, message: 'temporarily overloaded' }],
    ['uncertain transport failure', { reset: true, initial: 'chat_completions' }],
  ]) await scenario(`${name} does not select another protocol`, async () => {
    const item = await fixture({ success: 'responses', ...mode })
    assert.notEqual((await inference(item)).status, 200)
    onlyProtocol(item, 'chat_completions')
  })
  await scenario('response content prevents automatic replay after a truncated stream', async () => {
    const item = await fixture({ success: 'chat_completions', partial: true })
    const result = await inference(item, '/v1/chat/completions', { stream: true })
    assert(JSON.stringify(result.body).includes('protocol-ok'))
    assert.deepEqual(sequence(item), ['chat_completions'])
  })
  await scenario('zero resend budget prevents protocol fallback', async () => {
    await policy(0)
    const item = await fixture({ success: 'responses' })
    assert.equal((await inference(item)).status, 503)
    assert.deepEqual(sequence(item), ['chat_completions'])
  })
  await scenario('zero rule resend override prevents fallback despite the global budget', async () => {
    await policy(3, false, 0)
    const item = await fixture({ success: 'responses' })
    assert.equal((await inference(item)).status, 503)
    assert.deepEqual(sequence(item), ['chat_completions'])
  })
  await scenario('positive rule resend override allows fallback with a zero global budget', async () => {
    await policy(0, false, 1)
    const item = await fixture({ success: 'responses' })
    assert.equal((await inference(item)).status, 200)
    assert.deepEqual(sequence(item), ['chat_completions', 'responses'])
  })
  await scenario('explicit stop policy prevents protocol fallback', async () => {
    await policy(3, true)
    const item = await fixture({ success: 'responses' })
    assert.equal((await inference(item)).status, 503)
    assert.deepEqual(sequence(item), ['chat_completions'])
  })
  await scenario('all four text protocols are bounded by one shared resend budget', async () => {
    const item = await fixture({ success: 'gemini' })
    assert.equal((await inference(item)).status, 200)
    assert.deepEqual(sequence(item), ['chat_completions', 'responses', 'anthropic', 'gemini'])
    await policy(1)
    const limited = await fixture({ success: 'gemini' })
    assert.equal((await inference(limited)).status, 503)
    assert.deepEqual(sequence(limited), ['chat_completions', 'responses'])
  })
  await scenario('all rejected protocols preserve the final upstream error', async () => {
    const item = await fixture({ success: 'none', protocolMessage: true })
    const result = await inference(item)
    assert.equal(result.status, 503)
    assert.match(result.body.error.message, /No available channel.*gemini/)
    assert.deepEqual(sequence(item), ['chat_completions', 'responses', 'anthropic', 'gemini'])
  })
  await scenario('exhausted automatic account allows another account within the same request budget', async () => {
    await policy(1, false, undefined, 3)
    const item = await fixture({ success: 'none', secondAccount: true }, { secondAccount: true })
    assert.equal((await inference(item)).status, 200)
    assert.deepEqual(sequence(item), ['chat_completions', 'responses', 'chat_completions'])
    assert.deepEqual(calls.filter(call => call.id === item.id).map(call => call.authorization),
      [`Bearer ${item.id}-key`, `Bearer ${item.id}-key`, `Bearer ${item.id}-second`])
  })
  await scenario('exhausted automatic channel allows a healthy channel without resetting resends', async () => {
    await policy(1, false, undefined, 3)
    const first = await fixture({ success: 'none' })
    const second = await fixture({ success: 'chat_completions' })
    const profiles = await ok('/api/routing/groups')
    const saved = profiles.groups.find(row => row.group.id === first.id)
    const group = structuredClone(saved.group)
    group.members.push({ id: 'healthy', provider: second.provider.id, model: wireModel, included: true, accounts: [], accountScope: 'all' })
    await ok('/api/routing/groups', { id: group.id, group, revision: saved.revision }, 'PUT')
    assert.equal((await inference(first)).status, 200)
    assert.deepEqual(sequence(first), ['chat_completions', 'responses'])
    assert.deepEqual(sequence(second), ['chat_completions'])
  })
  await scenario('channel configuration changes stop automatic protocol fallback', async () => {
    const item = await fixture({ success: 'responses', rejectDelay: 250 })
    const pending = inference(item)
    const deadline = Date.now() + 5000
    while (!sequence(item).length) { assert(Date.now() < deadline); await delay(10) }
    await ok('/api/custom-providers/update', { id: item.provider.id, name: 'changed during request' })
    assert.notEqual((await pending).status, 200)
    assert.deepEqual(sequence(item), ['chat_completions'])
  })
  await scenario('cancelled requests do not consume another protocol', async () => {
    const item = await fixture({ success: 'responses', rejectDelay: 500 })
    const controller = new AbortController()
    const pending = fetch(base + '/v1/chat/completions', { method: 'POST',
      headers: { Authorization: `Bearer ${adminKey}`, 'Content-Type': 'application/json' },
      body: JSON.stringify({ model: item.model, stream: false, messages: [{ role: 'user', content: 'cancel' }] }),
      signal: controller.signal })
    const deadline = Date.now() + 5000
    while (!sequence(item).length) { assert(Date.now() < deadline); await delay(10) }
    controller.abort()
    await assert.rejects(pending)
    await delay(650)
    assert.deepEqual(sequence(item), ['chat_completions'])
  })
  await scenario('automatic flag defaults false and survives explicit updates', async () => {
    const item = await fixture({ success: 'responses' }, { omitAuto: true })
    assert.equal(item.provider.autoDetectProtocol, false)
    const enabled = await ok('/api/custom-providers/update', { id: item.provider.id, autoDetectProtocol: true })
    assert.equal(enabled.provider.autoDetectProtocol, true)
    const renamed = await ok('/api/custom-providers/update', { id: item.provider.id, name: 'renamed' })
    assert.equal(renamed.provider.autoDetectProtocol, true)
    const disabled = await ok('/api/custom-providers/update', { id: item.provider.id, autoDetectProtocol: false })
    assert.equal(disabled.provider.autoDetectProtocol, false)
    assert.equal((await request('/api/custom-providers/update', { id: item.provider.id, autoDetectProtocol: 'true' })).status, 400)
    const invalid = await request('/api/custom-providers', { name: 'bad flag', protocol: 'chat_completions',
      baseUrl: `http://127.0.0.1:${upstream.address().port}/v1`, autoDetectProtocol: 'true' })
    assert.equal(invalid.status, 400)
  })
  if (failed.length) process.exitCode = 1
} catch (error) { failed.push({ name: 'fixture', error: error.stack }); console.error(error); process.exitCode = 1 }
finally {
  await writeFile(path.join(directory, 'results.json'), JSON.stringify({ passed, failed, calls, proxyCalls, requestRecords }, null, 2))
  await writeFile(path.join(directory, 'server.log'), output)
  if (gateway?.exitCode === null) gateway.kill()
  if (gatewayExit) await Promise.race([gatewayExit, delay(5000)])
  for (const socket of sockets) socket.destroy()
  for (const proxy of proxyServers) { proxy.closeAllConnections(); await new Promise(resolve => proxy.close(resolve)) }
  upstream.closeAllConnections()
  await new Promise(resolve => upstream.close(resolve))
  console.log(`Evidence ${directory}`)
}
