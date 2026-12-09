// Local HTTP integration for upstream 3.6.6 and the fork's permission contracts.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import http from 'node:http'
import { randomUUID } from 'node:crypto'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { createFixturePanelSession } from './fixtures/panel-session.mjs'

const executable = path.resolve(process.argv[2])
const home = await mkdtemp(path.join(os.tmpdir(), 'agent2api-sync366-'))
const calls = []
const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+ip1sAAAAASUVORK5CYII='
const upstream = http.createServer(async (req, res) => {
  let raw = ''; for await (const chunk of req) raw += chunk
  const body = raw ? JSON.parse(raw) : null
  calls.push({ path: req.url, headers: req.headers, body })
  res.setHeader('content-type', 'application/json')
  if (req.method === 'GET') {
    if (req.headers['x-catalog-fixture'] !== 'required') {
      res.writeHead(401); res.end(JSON.stringify({ error: { message: 'catalog header absent' } })); return
    }
    res.end(JSON.stringify({ data: [{ id: 'wire-model' }] })); return
  }
  if (req.url.endsWith('/images/generations')) {
    res.end(JSON.stringify({ created: 1, data: [{ b64_json: png }] })); return
  }
  if (body.stream) {
    res.setHeader('content-type', 'text/event-stream')
    res.end(`data: ${JSON.stringify({ id: 'fixture', object: 'chat.completion.chunk', model: body.model,
      choices: [{ index: 0, delta: { role: 'assistant', content: 'fixture-ok' }, finish_reason: null }] })}\n\ndata: ${JSON.stringify({
      id: 'fixture', object: 'chat.completion.chunk', model: body.model,
      choices: [{ index: 0, delta: {}, finish_reason: 'stop' }], usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 },
    })}\n\ndata: [DONE]\n\n`); return
  }
  res.end(JSON.stringify({ id: 'fixture', object: 'chat.completion', model: body.model,
    choices: [{ index: 0, message: { role: 'assistant', content: 'fixture-ok' }, finish_reason: 'stop' }],
    usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } }))
})
upstream.listen(0, '127.0.0.1'); await once(upstream, 'listening')
const baseUrl = `http://127.0.0.1:${upstream.address().port}/v1`
const reserve = http.createServer(); reserve.listen(0, '127.0.0.1'); await once(reserve, 'listening')
const port = reserve.address().port; await new Promise(resolve => reserve.close(resolve))
const base = `http://127.0.0.1:${port}`, admin = 'sync366-fixture-key'
const child = spawn(executable, [], { cwd: home, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'], env: {
  ...process.env, AGENT2API_PROXY_HOME: home, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
  AGENT2API_PROXY_API_KEY: admin, AGENT2API_ACCOUNT_KEY: '7'.repeat(64), AGENT2API_SELF_UPDATE: '0',
  AGENT2API_CAPTCHA_ENABLED: '0', AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '',
  AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '',
} })
let logs = '', panelToken = ''
for (const stream of [child.stdout, child.stderr]) stream.on('data', value => { logs = (logs + value).slice(-12000) })
const exited = once(child, 'exit')
async function request(endpoint, body, key = admin, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(base + endpoint, { method, headers: { 'content-type': 'application/json',
    ...(key ? { authorization: `Bearer ${key}` } : { 'x-panel-token': panelToken }) },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(20000) })
  const json = await response.json()
  return { status: response.status, body: json.success === true && json.data ? json.data : json }
}
async function ok(endpoint, body, key, method) {
  const result = await request(endpoint, body, key, method)
  assert.equal(result.status, 200, `${endpoint}: ${JSON.stringify(result.body)}`)
  return result.body
}
try {
  let ready = false
  for (let i = 0; i < 120; i++) {
    assert.equal(child.exitCode, null)
    try { if ((await fetch(base + '/health')).ok) { ready = true; break } } catch {}
    await delay(250)
  }
  assert.ok(ready)
  panelToken = (await createFixturePanelSession(base, { username: 'sync366', password: 'local-fixture-password' })).accessToken
  const channel = await ok('/api/custom-providers', { name: 'Payload fixture', baseUrl, protocol: 'chat_completions',
    headers: { 'x-catalog-fixture': 'required', 'x-forward-fixture': 'custom' },
    extraBody: { temperature: 0.25, fixture_flag: true }, extraBodyMode: 'override',
    keyGroups: [{ id: 'fixture-group', apiKeys: ['fixture-a', 'fixture-b'], models: ['wire-model'], enabled: true }] })
  const provider = channel.provider.id, account = channel.accounts[0].id, otherAccount = channel.accounts[1].id
  for (const payload of [{ providerId: provider }, { providerId: provider, accountId: account }]) {
    const catalog = await ok('/api/custom-providers/fetch-models', payload, null)
    assert.deepEqual(catalog.models, ['wire-model'])
    assert.equal(calls.at(-1).headers['x-catalog-fixture'], 'required')
  }
  console.log('PASS: saved-provider and saved-account model fetch uses configured headers')
  if (!process.argv.includes('--headers-only')) {
    const groups = await ok('/api/routing/groups')
    const group = { id: 'bound-group', name: 'Bound group', model: 'Public/Fixture', strategy: 'order', sticky: 'off',
      members: [{ id: 'fixture-member', provider, model: 'wire-model', accounts: [account, otherAccount], included: true }] }
    await ok('/api/routing/groups', { id: group.id, group, revision: groups.newRevision }, admin, 'PUT')
    const key = (await ok('/api/keys', { name: 'Bound key', key: randomUUID(), allowedAccounts: [account],
      allowedRoutingGroups: [group.id], allowedProviders: [provider] })).created
    assert.deepEqual((await ok('/v1/models', undefined, key.key)).data.map(item => item.id), [group.model])
    const reply = await ok('/v1/chat/completions', { model: group.model, stream: false, temperature: 1,
      messages: [{ role: 'user', content: 'fixture' }] }, key.key)
    assert.equal(reply.choices[0].message.content, 'fixture-ok')
    assert.equal(calls.at(-1).headers.authorization, 'Bearer fixture-a')
    assert.equal(calls.at(-1).headers['x-forward-fixture'], 'custom')
    assert.equal(calls.at(-1).body.temperature, 0.25)
    assert.equal(calls.at(-1).body.fixture_flag, true)
    const before = calls.length
    assert.equal((await request('/api/keys', undefined, key.key)).status, 403)
    assert.equal((await request('/api/models/test', { provider, model: 'wire-model', account_id: otherAccount,
      stream: false, prompt: 'fixture' }, key.key)).status, 404)
    assert.equal((await request('/api/models/test', { provider, model: 'unrelated-model', account_id: account,
      stream: false, prompt: 'fixture' }, key.key)).status, 404)
    assert.equal(calls.length, before, 'Denied source tests must not dispatch upstream')
    const test = await ok('/api/models/test', { provider, model: 'wire-model', account_id: account,
      stream: false, prompt: 'fixture' }, key.key)
    assert.equal(test.success, true, JSON.stringify(test))
    assert.equal(calls.at(-1).headers.authorization, 'Bearer fixture-a')
    await ok(`/api/keys/${key.id}`, { name: 'Renamed bound key' }, admin, 'PATCH')
    const saved = (await ok('/api/keys')).keys.find(item => item.id === key.id)
    assert.deepEqual(saved.allowedAccounts, [account]); assert.deepEqual(saved.allowedRoutingGroups, [group.id])
    console.log('PASS: bound routes/accounts, source-test permissions, denied management, payload overrides and PATCH preservation')
    const image = await ok('/api/custom-providers', { name: 'Image fixture', protocol: 'images', baseUrl,
      keyGroups: [{ id: 'image-group', apiKeys: ['image-key'], models: ['wire-image'], enabled: true }] })
    const imageTest = await ok('/api/models/test', { provider: image.provider.id, model: 'wire-image',
      account_id: image.accounts[0].id, protocol: 'images_generations', prompt: 'fixture cat' })
    assert.equal(imageTest.success, true, JSON.stringify(imageTest))
    assert.equal(imageTest.images.length, 1)
    console.log('PASS: image model test returns a real fixture image')
  }
  assert.equal((await fetch(base + '/health')).status, 200)
} catch (error) {
  console.error(logs); throw error
} finally {
  child.kill(); await Promise.race([exited, delay(5000)])
  if (child.exitCode === null) { child.kill('SIGKILL'); await exited }
  upstream.closeAllConnections(); await new Promise(resolve => upstream.close(resolve))
  assert.equal(path.dirname(home), path.resolve(os.tmpdir()))
  assert.ok(path.basename(home).startsWith('agent2api-sync366-'))
  await rm(home, { recursive: true, force: true })
}
