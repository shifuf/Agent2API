// Isolated browser + gateway regression. Pass a freshly built gateway binary.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createRequire } from 'node:module'
import { mkdtemp, rm } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { randomUUID } from 'node:crypto'
import { setTimeout as delay } from 'node:timers/promises'
import { createFixturePanelSession, installFixturePanelSession } from './fixtures/panel-session.mjs'

const binary = path.resolve(process.argv[2])
const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const home = await mkdtemp(path.join(os.tmpdir(), 'agent2api-key-models-'))
const gatewayKey = randomUUID()
const catalogs = { 'claude-fixture-key': ['claude-opus-5-5'], 'gpt-fixture-key': ['gpt-6-astra', 'gpt-6.1-sol'] }
const discoveries = [], calls = []
const upstream = http.createServer(async (request, response) => {
  const key = String(request.headers.authorization || '').replace(/^Bearer /, '')
  response.setHeader('Content-Type', 'application/json')
  if (request.method === 'GET') {
    discoveries.push(key)
    response.end(JSON.stringify({ data: (catalogs[key] || []).map(id => ({ id })) }))
    return
  }
  const chunks = []
  for await (const chunk of request) chunks.push(chunk)
  const body = JSON.parse(Buffer.concat(chunks))
  calls.push({ key, model: body.model })
  if (!catalogs[key]?.includes(body.model)) {
    response.writeHead(404)
    response.end(JSON.stringify({ error: { code: 'model_not_found', message: `Model "${body.model}" is not supported by any configured account in this group` } }))
    return
  }
  response.setHeader('Content-Type', 'text/event-stream')
  response.end(`data: ${JSON.stringify({ id: 'fixture', model: body.model, choices: [{ index: 0, delta: { content: key }, finish_reason: null }] })}\n\ndata: ${JSON.stringify({ id: 'fixture', model: body.model, choices: [{ index: 0, delta: {}, finish_reason: 'stop' }] })}\n\ndata: [DONE]\n\n`)
})
await new Promise(resolve => upstream.listen(0, '127.0.0.1', resolve))
const reservation = http.createServer()
await new Promise(resolve => reservation.listen(0, '127.0.0.1', resolve))
const port = reservation.address().port
await new Promise(resolve => reservation.close(resolve))
const base = `http://127.0.0.1:${port}`
const server = spawn(binary, [], { cwd: home, env: { ...process.env,
  AGENT2API_PROXY_HOME: home, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
  AGENT2API_PROXY_API_KEY: gatewayKey, AGENT2API_ACCOUNT_KEY: '7'.repeat(64),
  AGENT2API_UI_DIR: path.join(repository, 'desktop-tauri/ui'), AGENT2API_SELF_UPDATE: '0', AGENT2API_CAPTCHA_ENABLED: '0',
  AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '',
}, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] })
const exited = once(server, 'exit')
let session, browser, logs = ''
for (const stream of [server.stdout, server.stderr]) stream.on('data', data => { logs = (logs + data).slice(-10000) })
async function api(endpoint, body, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(base + endpoint, { method,
    headers: { 'Content-Type': 'application/json', 'x-panel-token': session.accessToken },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(20000) })
  const value = await response.json()
  assert.equal(response.status, 200, `${endpoint}: ${JSON.stringify(value)}`)
  return value.success === true ? value.data : value
}
try {
  for (let attempt = 0; ; attempt++) {
    assert.ok(attempt < 150 && server.exitCode === null, logs)
    try { if ((await fetch(base + '/health')).ok) break } catch {}
    await delay(200)
  }
  session = await createFixturePanelSession(base, { username: 'fixture', password: randomUUID() + 'Aa!' })
  const created = await api('/api/custom-providers', { name: 'Per-Key model fixture', protocol: 'chat_completions',
    baseUrl: `http://127.0.0.1:${upstream.address().port}/v1`, keyGroups: [{ id: 'shared', enabled: true,
      models: Object.values(catalogs).flat(), keyEntries: [
        { apiKey: Object.keys(catalogs)[0], name: 'Claude Key' }, { apiKey: Object.keys(catalogs)[1], name: 'GPT Key' },
      ] }] })
  const providerId = created.provider.id
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright')
  browser = process.env.BROWSER_CDP_URL
    ? await chromium.connectOverCDP(process.env.BROWSER_CDP_URL)
    : await chromium.launch({ headless: true, executablePath: process.env.BROWSER_EXECUTABLE,
      args: process.platform === 'linux' ? ['--no-sandbox'] : [] })
  const context = await browser.newContext({ locale: 'zh-CN', serviceWorkers: 'block' })
  await installFixturePanelSession(context, base, session, gatewayKey)
  const page = await context.newPage()
  const errors = []
  page.on('pageerror', error => errors.push(error.message))
  await page.goto(base, { waitUntil: 'domcontentloaded' })
  await page.getByRole('button', { name: '跳过并直接进入', exact: true }).click()
  await page.locator('.nav-item[data-page="accounts"]').click()
  await page.getByRole('button', { name: /添加账号/ }).first().click()
  await page.locator(`button[data-provider="${providerId}"]`).click()
  await page.getByRole('button', { name: '管理渠道 Key 分组与模型', exact: true }).click()
  const editor = page.getByRole('dialog', { name: '编辑渠道', exact: true })
  await editor.getByRole('button', { name: '获取全部分组模型', exact: true }).click()
  const panel = editor.locator('[data-channel-panel="models"]')
  await panel.getByRole('button', { name: '确认选择', exact: true }).waitFor()
  assert.deepEqual(discoveries.sort(), Object.keys(catalogs).sort(), 'Discover every Key in the shared group')
  await panel.getByRole('button', { name: '全选', exact: true }).click()
  await panel.getByRole('button', { name: '确认选择', exact: true }).click()
  const saved = page.waitForResponse(response => response.url().endsWith('/api/custom-providers/update') && response.request().method() === 'POST')
  await editor.getByRole('button', { name: '保存', exact: true }).click()
  assert.equal((await saved).status(), 200)
  await editor.waitFor({ state: 'hidden' })
  const readKeys = async () => (await api('/api/custom-providers')).providers.find(p => p.id === providerId).keyGroups[0].keys
  let keys = await readKeys()
  for (const [index, catalog] of Object.values(catalogs).entries()) assert.deepEqual(keys[index].models, catalog)
  await page.evaluate(() => window.wbAddAccountModal?.close())
  await page.reload()
  await page.getByRole('button', { name: /添加账号/ }).first().click()
  await page.locator(`button[data-provider="${providerId}"]`).click()
  await page.getByRole('button', { name: '管理渠道 Key 分组与模型', exact: true }).click()
  const reopened = page.getByRole('dialog', { name: '编辑渠道', exact: true })
  const select = reopened.getByRole('combobox', { name: '用于获取模型的 Key', exact: true })
  for (const [index, name] of ['Claude Key', 'GPT Key'].entries()) {
    await select.selectOption({ label: name })
    const row = reopened.locator('[data-channel-model-group="0"]')
    assert.deepEqual(await row.locator('.channel-model-preview code').allTextContents(), Object.values(catalogs)[index])
  }
  await reopened.locator('[data-channel-model-group="0"]').getByRole('button', { name: '选择模型', exact: true }).click()
  const manual = reopened.locator('[data-channel-panel="models"]')
  await manual.getByRole('textbox', { name: '自定义模型 ID', exact: true }).fill('gpt-manual')
  await manual.getByRole('button', { name: '添加', exact: true }).click()
  await manual.getByRole('button', { name: '确认选择', exact: true }).click()
  await reopened.locator('[data-channel-model-group="0"]').getByRole('button', { name: '获取模型', exact: true }).click()
  await manual.getByRole('checkbox', { name: 'gpt-manual', exact: true }).waitFor()
  assert.equal(await manual.getByRole('checkbox', { name: 'gpt-manual', exact: true }).isChecked(), true,
    'Refreshing a catalog must preserve an explicit manual selection')
  await manual.getByRole('button', { name: '取消', exact: true }).click()
  await reopened.getByRole('button', { name: '取消', exact: true }).click()
  for (const [model, expectedKey] of Object.entries(catalogs).flatMap(([key, models]) => models.map(model => [model, key]))) {
    const group = { id: model, name: model, model, strategy: 'order', sticky: 'auto', members: [
      { id: 'source', provider: providerId, model, included: true, accountScope: 'all', accounts: [] },
    ] }
    const groups = await api('/api/routing/groups')
    await api('/api/routing/groups', { id: model, group, revision: groups.newRevision }, 'PUT')
    const preview = await api('/api/routing/preview', { model })
    assert.deepEqual(preview.queue.ordered.map(entry => entry.name), [expectedKey.startsWith('gpt') ? 'GPT Key' : 'Claude Key'])
    for (const stream of [false, true]) {
      const before = calls.length
      const response = await fetch(base + '/v1/chat/completions', { method: 'POST', headers: {
        Authorization: 'Bearer ' + gatewayKey, 'Content-Type': 'application/json',
      }, body: JSON.stringify({ model, stream, messages: [{ role: 'user', content: 'fixture' }] }), signal: AbortSignal.timeout(20000) })
      assert.equal(response.status, 200)
      assert.ok((await response.text()).includes(expectedKey))
      assert.deepEqual(calls.slice(before), [{ key: expectedKey, model }], 'Wrong Key must never receive a request')
    }
  }
  assert.deepEqual(errors, [])
  console.log('PASS: per-Key discovery, browser confirmation, persisted independent selections, reopen, routing preview and six forwards with zero requests to the wrong Key')
} finally {
  await browser?.close()
  if (server.exitCode === null) server.kill()
  await exited
  await new Promise(resolve => upstream.close(resolve))
  await rm(home, { recursive: true, force: true })
}
