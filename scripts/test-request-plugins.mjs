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
    headers: { 'content-type': 'application/json', connection: 'close', ...(headers ?? { 'x-panel-token': session.accessToken }) },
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
  assert.deepEqual(new Set(view.accounts.map(item => item.id)), new Set(providers.map(account)))
  assert.ok(!JSON.stringify(view).includes(secret))
  checks.push('compatible saved accounts are listed without secrets')
  await api(`/api/accounts/${account(providers[1])}`, 'PATCH', { baseUrl: 'https://example.invalid/v1' })
  await api(`/api/accounts/${account(providers[2])}`, 'PATCH', { baseUrl: 'https://api.xingchiapi.com/v1' })
  view = await api(endpoint)
  assert.deepEqual(new Set(view.accounts.map(item => item.id)), new Set(providers.map(account)))
  checks.push('strategy selection remains explicit after account URL changes')
  const saved = { ...view.config, enabled: true, accountIds: [account(providers[0])], headerName: 'session_id', maxAttempts: 1 }
  for (const invalid of [
    { ...saved, accountIds: ['missing-account'] }, { ...saved, accountIds: [] },
    { ...saved, headerName: 'authorization' }, { ...saved, maxAttempts: 2 }, { ...saved, surprise: true }, { ...saved, maxTurns: 99 }, { ...saved, tokenAccountIds: ['missing-account'] },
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
  const calls = []
  let failureScenario = null
  const frame = value => `data: ${JSON.stringify(value)}\n\n`
  const mock = http.createServer(async (request, response) => {
    if (request.method === 'GET') { response.setHeader('Content-Type', 'application/json'); response.end(JSON.stringify({ data: [{ id: 'wire' }] })); return }
    const chunks = []; for await (const chunk of request) chunks.push(chunk)
    const body = JSON.parse(Buffer.concat(chunks).toString())
    calls.push({ path: request.url, body, headers: request.headers })
    const credential = request.headers.authorization || request.headers['x-api-key']
    const selected = credential === 'Bearer local-fixture-key' || credential === 'local-fixture-key'
    const compacted = JSON.stringify(body).includes('turn-guard-checkpoint')
    if (failureScenario && selected && (failureScenario === 'image' || failureScenario === 'invalid' || failureScenario === 'unrecoverable' || !compacted)) {
      const message = failureScenario === 'image' ? '今日暂不支持发送图片，请用文字描述后重试。'
        : failureScenario === 'invalid' ? 'invalid request field messages'
        : failureScenario === 'tokens' ? 'This conversation exceeds the context window (270k tokens per conversation). Type /compact or /new.'
        : '当前会话模型已回复 105 轮，达到上限。Codex 请输入 /compact 压缩上下文后继续。This conversation has reached 105 model turns.'
      response.writeHead(400, { 'Content-Type': 'application/json' })
      response.end(JSON.stringify({ error: { type: 'invalid_request_error', message } }))
      return
    }
    response.writeHead(200, { 'Content-Type': 'text/event-stream' })
    if (request.url.endsWith('/responses')) {
      response.write(frame({ type: 'response.output_text.delta', delta: 'guard-ok' }))
      response.end(frame({ type: 'response.completed', response: { id: 'guard-response', model: body.model,
        status: 'completed', output: [{ type: 'message', role: 'assistant', content: [{ type: 'output_text', text: 'guard-ok' }] }],
        usage: { input_tokens: 1, output_tokens: 1 } } }))
    } else if (request.url.endsWith('/messages')) {
      response.write(frame({ type: 'message_start', message: { id: 'guard-message', role: 'assistant', model: body.model, usage: { input_tokens: 1 } } }))
      response.write(frame({ type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text: 'guard-ok' } }))
      response.write(frame({ type: 'message_delta', delta: { stop_reason: 'end_turn' }, usage: { output_tokens: 1 } }))
      response.end(frame({ type: 'message_stop' }))
    } else {
      response.write(frame({ id: 'guard-chat', object: 'chat.completion.chunk', model: body.model,
        choices: [{ index: 0, delta: { role: 'assistant', content: 'guard-ok' }, finish_reason: null }] }))
      response.end(frame({ id: 'guard-chat', object: 'chat.completion.chunk', model: body.model,
        choices: [{ index: 0, delta: {}, finish_reason: 'stop' }], usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } }) + 'data: [DONE]\n\n')
    }
  }).listen(0, '127.0.0.1')
  mock.keepAliveTimeout = 60000
  mock.headersTimeout = 65000
  await once(mock, 'listening')
  try {
    for (const protocol of ['responses', 'chat_completions', 'anthropic']) {
      const added = await api('/api/custom-providers', 'POST', { name: `Guard ${protocol}`, protocol,
        baseUrl: `http://127.0.0.1:${mock.address().port}/v1`, models: [{ id: 'wire', enabled: true }],
        keyGroups: [{ id: 'keys', enabled: true, models: ['wire'], apiKeys: ['local-fixture-key'] }] })
      const source = added.provider.id
      const accountId = added.accounts[0].id
      const catalog = await api('/api/routing/groups')
      const model = `guard-${protocol}`
      await api('/api/routing/groups', 'PUT', { id: model, revision: catalog.newRevision,
        group: { id: model, model, name: model, enabled: true, strategy: 'order', sticky: 'off',
          members: [{ id: 'source', provider: source, model: 'wire', included: true, accountScope: 'all', accounts: [] }] } })
      view = await api(endpoint)
      const config = { ...view.config, enabled: true, accountIds: [accountId], tokenAccountIds: [] }
      await api(endpoint, 'PUT', { config, revision: view.revision })
      const history = [{ role: 'user', content: 'initial task' }]
      for (let i = 0; i < 100; i++) {
        history.push({ role: 'assistant', content: `answer ${i}` }, { role: 'user', content: `steer ${i}` })
      }
      const before = calls.length
      await api('/v1/chat/completions', 'POST', { model, stream: false, messages: history,
        prompt_cache_key: 'fixture-session' }, 200, { Authorization: `Bearer ${key}` })
      assert.equal(calls.length, before + 1, 'Guard compacts before the first actual upstream send')
      const sent = calls.at(-1).body
      const serialized = JSON.stringify(sent)
      assert.ok(serialized.includes('turn-guard-checkpoint'))
      assert.ok(serialized.includes('initial task') && serialized.includes('steer 99'))
      assert.equal(calls.at(-1).headers.authorization || calls.at(-1).headers['x-api-key'],
        protocol === 'anthropic' ? 'local-fixture-key' : 'Bearer local-fixture-key')
      assert.equal(sent.model, 'wire')
      if (protocol === 'responses') assert.ok(sent.prompt_cache_key.endsWith('-ep1'))
      assert.equal(history.length,201,'Client history remains intact')
      checks.push(`actual routed ${protocol} sender compacts before sending and preserves credentials, initial task and tail`)
      if (protocol === 'responses') {
        const input = [{ role: 'system', content: 'system exact' }, { role: 'user', content: 'initial task' }]
        for (let i = 0; i < 100; i++) {
          input.push({ type: 'function_call', call_id: `call-${i}`, name: 'exec_command', arguments: '{"cmd":"echo fixture"}' },
            { type: 'function_call_output', call_id: `call-${i}`, output: 'fixture' }, { role: 'user', content: `steer ${i}` })
        }
        const original = JSON.stringify(input)
        const request = { model, stream: false, input, prompt_cache_key: 'native-session' }
        await api('/v1/responses', 'POST', request, 200, { Authorization: `Bearer ${key}` })
        assert.equal(calls.at(-1).body.prompt_cache_key, 'native-session-ep1')
        assert.ok(JSON.stringify(calls.at(-1).body).includes('turn-guard-checkpoint'))
        assert.equal(JSON.stringify(input), original)
        const tail = calls.at(-1).body.input
        const firstCall = tail.find(item => item.type === 'function_call')
        assert.equal(firstCall.call_id, 'call-55')
        assert.ok(tail.some(item => item.type === 'function_call_output' && item.call_id === 'call-55'))
        view = await api(endpoint)
        await api(endpoint, 'PUT', { config: { ...view.config, mode: 'handoff' }, revision: view.revision })
        await api('/v1/responses', 'POST', { ...request, input: input.slice(0, 2 + 86 * 3) }, 200, { Authorization: `Bearer ${key}` })
        assert.ok(JSON.stringify(calls.at(-1).body).includes('turn-guard-session-handoff'))
        view = await api(endpoint)
        await api(endpoint, 'PUT', { config: { ...view.config, enabled: false }, revision: view.revision })
        await api('/v1/responses', 'POST', request, 200, { Authorization: `Bearer ${key}` })
        assert.equal(calls.at(-1).body.prompt_cache_key, 'native-session')
        assert.deepEqual(calls.at(-1).body.input, input)
        checks.push('native Responses tools, handoff mode, original history and disabled pass-through verified')

        view = await api(endpoint)
        await api(endpoint, 'PUT', { config: { ...view.config, enabled: true, mode: 'checkpoint' }, revision: view.revision })
        failureScenario = 'turns'
        const beforeRecovery = calls.length
        await api('/v1/responses', 'POST', { ...request, input: input.slice(0, 2 + 40 * 3) }, 200, { Authorization: 'Bearer ' + key })
        const recovered = calls.slice(beforeRecovery)
        assert.equal(recovered.length, 2)
        assert.ok(JSON.stringify(recovered[1].body).includes('turn-guard-checkpoint'))
        assert.notEqual(recovered[0].body.prompt_cache_key, recovered[1].body.prompt_cache_key)
        assert.ok(recovered[1].body.input.some(item => item.type === 'function_call' && item.call_id === 'call-39'))
        assert.ok(recovered[1].body.input.some(item => item.type === 'function_call_output' && item.call_id === 'call-39'))
        assert.ok(recovered[1].body.input.some(item => item.type === 'function_call' && item.call_id === 'call-9'))
        for (const body of [
          { ...request, input: input.slice(0, 2 + 12 * 3) },
          { ...request, input: input.slice(0, 2 + 40 * 3), previous_response_id: 'upstream-only-history' },
        ]) {
          const before = calls.length
          await api('/v1/responses', 'POST', body, 400, { Authorization: 'Bearer ' + key })
          assert.equal(calls.length, before + 1)
        }
        view = await api(endpoint)
        await api(endpoint, 'PUT', { config: { ...view.config, rotateCacheKey: false }, revision: view.revision })
        const beforeNoRotation = calls.length
        await api('/v1/responses', 'POST', { ...request, input: input.slice(0, 2 + 40 * 3) }, 200, { Authorization: 'Bearer ' + key })
        assert.equal(calls.length, beforeNoRotation + 2)
        assert.equal(calls.at(-1).body.prompt_cache_key, 'native-session')
        view = await api(endpoint)
        await api(endpoint, 'PUT', { config: { ...view.config, rotateCacheKey: true }, revision: view.revision })
        failureScenario = null
        checks.push('native Responses context-limit recovery retains paired tool history')
        checks.push('thin local history and remote-only state skip recovery; disabled cache rotation is respected')
      }

      const alternative = await api('/api/custom-providers', 'POST', { name: 'Alternative ' + protocol, protocol,
        baseUrl: 'http://127.0.0.1:' + mock.address().port + '/v1',
        keyGroups: [{ id: 'keys', enabled: true, models: ['wire'], apiKeys: ['local-alternative-key'] }] })
      const retrySettings = await api('/api/retry')
      for (const kind of ['image', 'turns', 'tokens', 'unrecoverable', 'disabled', 'unselected', 'paused', 'zero', 'invalid', 'combined']) {
        failureScenario = kind === 'disabled' || kind === 'unselected' || kind === 'paused' || kind === 'zero' ? 'turns' : kind === 'combined' ? null : kind
        const model = 'limit-' + protocol + '-' + kind
        const catalog = await api('/api/routing/groups')
        await api('/api/routing/groups', 'PUT', { id: model, revision: catalog.newRevision,
          group: { id: model, model, name: model, enabled: true, strategy: 'order', sticky: 'session', members: [
            { id: 'selected', provider: source, model: 'wire', included: true, accountScope: 'selected', accounts: [accountId] },
            { id: 'alternative', provider: alternative.provider.id, model: 'wire', included: true, accountScope: 'selected', accounts: [alternative.accounts[0].id] },
          ] } })
        view = await api(endpoint)
        await api(endpoint, 'PUT', { config: { ...view.config, enabled: kind !== 'disabled' && kind !== 'image',
          mode: kind === 'paused' ? 'paused' : 'checkpoint', accountIds: [kind === 'unselected' ? alternative.accounts[0].id : accountId],
          tokenAccountIds: kind === 'combined' ? [accountId] : [] }, revision: view.revision })
        if (kind === 'zero') await api('/api/retry', 'PUT', { retryCount: 0 })
        const messages = [{ role: 'system', content: 'system exact' }, { role: 'user', content: 'initial task exact' }]
        for (let index = 0; index < (kind === 'combined' ? 100 : 40); index++) messages.push(
          { role: 'assistant', content: 'answer ' + index, tool_calls: [{ id: 'limit-call-' + index, type: 'function', function: { name: 'exec_command', arguments: '{}' } }] },
          { role: 'tool', tool_call_id: 'limit-call-' + index, content: 'tool output ' + index + (kind === 'tokens' ? 'x'.repeat(30000) : '') },
          { role: 'user', content: 'limit steer ' + index })
        if (kind === 'image') messages.at(-1).content = [{ type: 'text', text: 'image task' },
          { type: 'image_url', image_url: { url: 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC' } }]
        const before = calls.length
        await api('/v1/chat/completions', 'POST', { model, stream: false, messages, prompt_cache_key: 'limit-session',
          tools: [{ type: 'function', function: { name: 'exec_command', parameters: { type: 'object' } } }] },
          kind === 'invalid' ? 400 : 200, { Authorization: 'Bearer ' + key })
        const sent = calls.slice(before)
        const selectedCalls = sent.filter(call => (call.headers.authorization || call.headers['x-api-key']).includes('local-fixture-key'))
        if (['image', 'disabled', 'unselected', 'paused', 'zero'].includes(kind)) {
          assert.equal(selectedCalls.length, 1)
          assert.equal(sent.length, 2)
          if (kind === 'image') assert.ok(/"type":"(?:input_image|image_url|image)"/.test(JSON.stringify(sent[1].body)))
        } else if (kind === 'invalid' || kind === 'combined') {
          assert.equal(selectedCalls.length, 1)
          assert.equal(sent.length, 1)
          if (kind === 'combined') assert.ok(JSON.stringify(sent[0].body).includes('turn-guard-checkpoint'))
        } else {
          assert.equal(selectedCalls.length, 2)
          assert.equal(sent.length, kind === 'unrecoverable' ? 3 : 2)
          assert.ok(JSON.stringify(sent[1].body).includes('turn-guard-checkpoint'))
          assert.ok(JSON.stringify(sent[1].body).includes('initial task exact') && JSON.stringify(sent[1].body).includes('limit steer 39'))
          assert.ok(JSON.stringify(sent[1].body).includes('limit-call-39') && JSON.stringify(sent[1].body).includes('tool output 39'))
          assert.equal(sent[0].headers.authorization || sent[0].headers['x-api-key'], sent[1].headers.authorization || sent[1].headers['x-api-key'])
          if (protocol === 'responses') assert.notEqual(sent[0].body.prompt_cache_key, sent[1].body.prompt_cache_key)
        }
        if (kind === 'zero') await api('/api/retry', 'PUT', { retryCount: retrySettings.retryCount })
        checks.push(protocol + ' ' + kind + ' context handling')
      }
      failureScenario = null
      if (protocol === 'anthropic') {
        const policy = await api('/api/routing/errors')
        const settings = { ...policy.defaults, resends: 2, switches: 10 }
        settings.rules.find(rule => rule.kind === 'bad_request').action = 'return_error'
        await api('/api/routing/errors', 'PUT', { settings, revision: policy.revision })
        view = await api(endpoint)
        await api(endpoint, 'PUT', { config: { ...view.config, enabled: true, tokenAccountIds: [], accountIds: [accountId] }, revision: view.revision })
        failureScenario = 'turns'
        const before = calls.length
        await api('/v1/chat/completions', 'POST', { model: 'limit-' + protocol + '-combined', stream: false,
          messages: history.slice(0, 1 + 12 * 2), prompt_cache_key: 'stop-session' }, 400, { Authorization: 'Bearer ' + key })
        assert.equal(calls.length, before + 1)
        checks.push('explicit return-error policy prevents context recovery and switching')
      }

    }
  } finally { mock.closeAllConnections(); await new Promise(resolve => mock.close(resolve)) }
  console.log(`PASS request plugin HTTP ${checks.length}/${checks.length}: ${checks.join('; ')}`)
} catch (error) { console.error(error.stack); if (error.cause) console.error(error.cause); process.exitCode = 1 }
finally {
  await stop()
  await writeFile(path.join(directory, 'server.log'), output)
  await writeFile(path.join(directory, 'result.json'), JSON.stringify({ passed: !process.exitCode, checks }, null, 2))
  console.log(`Evidence: ${directory}`)
}
