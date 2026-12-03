// Real browser submissions against an isolated gateway and local model fixture.
// PLAYWRIGHT_MODULE=/path/to/playwright node scripts/test-channel-key-submit.mjs SERVER [OUTPUT_ROOT] [--side-red]
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { createRequire } from 'node:module'
import { access, mkdir, mkdtemp, writeFile } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { fileURLToPath } from 'node:url'
import { createFixturePanelSession, installFixturePanelSession } from './fixtures/panel-session.mjs'

const args = process.argv.slice(2)
assert.ok(args[0], 'Pass the freshly built gateway binary')
const binary = path.resolve(args[0])
await access(binary)
const repository = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const outputRoot = args[1] && !args[1].startsWith('--') ? path.resolve(args[1]) : os.tmpdir()
await mkdir(outputRoot, { recursive: true })
const home = await mkdtemp(path.join(outputRoot, 'agent2api-key-submit-'))
const data = path.join(home, 'data')
const profile = path.join(home, 'profile')
await Promise.all([mkdir(data), mkdir(profile)])
const key = randomUUID()
const width = Number(process.env.KEY_SUBMIT_WIDTH || 1440)
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright')
const secrets = ['side-fixture-first-1001', 'side-fixture-keep-1002', 'browser-first-key-2001',
  'browser-second-key-2002', 'browser-append-key-2003', 'browser-paste-one-3001', 'browser-paste-two-3002', 'browser-paste-three-3003',
  'disabled-group-fixture-4001']
const upstream = http.createServer((request, response) => {
  response.setHeader('Content-Type', 'application/json')
  if (request.url?.endsWith('/models')) response.end(JSON.stringify({ data: [{ id: 'fixture-model', object: 'model' }] }))
  else { response.statusCode = 404; response.end('{}') }
})
await new Promise(resolve => upstream.listen(0, '127.0.0.1', resolve))
const upstreamUrl = `http://127.0.0.1:${upstream.address().port}/v1`
const reservation = http.createServer()
await new Promise(resolve => reservation.listen(0, '127.0.0.1', resolve))
const port = reservation.address().port
await new Promise(resolve => reservation.close(resolve))
const base = `http://127.0.0.1:${port}`
const env = { ...process.env, AGENT2API_PROXY_HOME: data, AGENT2API_HOST: '127.0.0.1',
  AGENT2API_PROXY_PORT: String(port), AGENT2API_PROXY_API_KEY: key, AGENT2API_ACCOUNT_KEY: '7'.repeat(64),
  AGENT2API_UI_DIR: path.join(repository, 'desktop-tauri/ui'), AGENT2API_SELF_UPDATE: '0', AGENT2API_CAPTCHA_ENABLED: '0',
  AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '',
  USERPROFILE: profile }
const server = spawn(binary, [], { cwd: data, env, windowsHide: true, stdio: ['ignore', 'pipe', 'pipe'] })
const serverExit = once(server, 'exit')
let serverLog = '', browser, page, session
for (const stream of [server.stdout, server.stderr]) stream.on('data', chunk => { serverLog += chunk })
const results = { width, steps: [], pageErrors: [], consoleErrors: [], submissions: [], accountRequests: [] }
const pause = ms => new Promise(resolve => setTimeout(resolve, ms))
const unwrap = value => value.success === true && Object.hasOwn(value, 'data') ? value.data : value
async function api(endpoint, body) {
  const response = await fetch(base + endpoint, { method: body === undefined ? 'GET' : 'POST',
    headers: { 'x-panel-token': session.accessToken, 'Content-Type': 'application/json' },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(15000) })
  assert.equal(response.status, 200, `Fixture API ${endpoint} must succeed`)
  return unwrap(await response.json())
}
async function channel(id) {
  const response = await api('/api/custom-providers')
  const text = JSON.stringify(response)
  for (const credential of secrets) assert.equal(text.includes(credential), false, 'Public channel GET must not expose complete credentials')
  const found = response.providers.find(provider => provider.id === id)
  assert.ok(found, 'The saved channel must remain in the database projection')
  return found
}
const publicRows = provider => provider.keyGroups.flatMap(group => group.keys.map(row => ({ accountId: row.accountId, name: row.name, enabled: row.enabled, tail: row.tail })))
async function step(name, action) {
  try {
    await action()
    results.steps.push({ name, passed: true })
    console.log('PASS', name)
  } catch (error) {
    results.steps.push({ name, passed: false, error: error.stack })
    await page?.screenshot({ path: path.join(home, `failed-${results.steps.length}.png`), fullPage: true }).catch(() => {})
    throw error
  }
}
async function open(provider = '__new__') {
  await page.getByRole('button', { name: /添加账号/ }).first().click()
  await page.locator(`button[data-provider="${provider}"]`).click()
  if (provider === '__new__') await page.locator('#custom-name-input:visible').waitFor()
  else await page.locator(`[id="append-channel-${provider}-0-keys"]:visible`).waitFor()
}
async function close() {
  await page.evaluate(() => window.wbAddAccountModal?.close())
  await page.waitForFunction(() => [...document.querySelectorAll('[data-key-row]')].every(node => !node.getClientRects().length))
}
async function editorFor(provider) {
  await open(provider)
  await page.getByRole('button', { name: '管理渠道 Key 分组与模型', exact: true }).click()
  const editor = page.getByRole('dialog', { name: '编辑渠道', exact: true })
  await editor.locator('#edit-channel-name').waitFor()
  return editor
}
async function submit(button, endpoint, label) {
  const pending = page.waitForResponse(response => new URL(response.url()).pathname === endpoint && response.request().method() === 'POST', { timeout: 30000 })
  await button.click()
  const response = await pending
  const value = await response.json()
  const input = response.request().postDataJSON()
  results.submissions.push({ label, status: response.status(), endpoint, groups: (input.keyGroups || []).map(group => ({
    id: group.id, accountIds: group.accountIds || [], retained: (group.keys || []).map(({ accountId, name, enabled }) => ({ accountId, name, enabled })),
    added: (group.keyEntries || []).map(({ name, enabled }) => ({ name, enabled })),
  })) })
  assert.equal(response.status(), 200, `${label}: a real browser submission must be accepted (${value.message || value.error?.message || ''})`)
  assert.notEqual(value.success, false, `${label}: the server must confirm the save`)
  return unwrap(value)
}
async function fillRow(row, name, credential, enabled = true) {
  await row.getByRole('textbox', { name: '账号名称', exact: true }).fill(name)
  await row.locator('input[aria-label="API Key"]').fill(credential)
  await row.getByRole('checkbox', { name: '启用账号', exact: true }).setChecked(enabled)
}

try {
  let ready = false
  for (let attempt = 0; attempt < 600; attempt++) {
    if (server.exitCode !== null) throw new Error('Gateway exited before readiness')
    try { if ((await fetch(base + '/health')).ok) { ready = true; break } } catch {}
    await pause(200)
  }
  assert.ok(ready, 'Isolated gateway must become ready')
  session = await createFixturePanelSession(base, { username: 'fixture', password: randomUUID() + 'Aa!' })
  // Only the side-panel regression is seeded through HTTP; subsequent user work is created by clicks.
  const seeded = await api('/api/custom-providers', { name: 'Side panel deletion fixture', protocol: 'chat_completions', baseUrl: upstreamUrl + '/side',
    keyGroups: [{ id: 'main', name: 'Main', enabled: true, models: ['fixture-model'], keyEntries: [
      { apiKey: secrets[0], name: 'Side remove', enabled: true }, { apiKey: secrets[1], name: 'Side keep', enabled: false },
    ] }] })
  const disabledSeed = await api('/api/custom-providers', { name: 'Unnamed disabled group fixture', protocol: 'chat_completions', baseUrl: upstreamUrl + '/disabled',
    keyGroups: [{ id: 'unnamed', name: '', enabled: false, models: ['fixture-model'],
      keyEntries: [{ apiKey: secrets[8], name: 'Disabled group account', enabled: true }] }] })
  browser = process.env.BROWSER_CDP_URL ? await chromium.connectOverCDP(process.env.BROWSER_CDP_URL)
    : await chromium.launch({ headless: true, executablePath: process.env.BROWSER_EXECUTABLE,
      args: [...(process.platform === 'linux' ? ['--no-sandbox'] : []),
        ...(process.env.BROWSER_SINGLE_PROCESS === '1' ? ['--no-zygote', '--single-process', '--disable-crash-reporter', '--disable-breakpad'] : [])] })
  const context = await browser.newContext({ locale: 'zh-CN', serviceWorkers: 'block', viewport: { width: 1440, height: width < 500 ? 844 : 1000 } })
  await installFixturePanelSession(context, base, session, key)
  page = await context.newPage()
  page.setDefaultTimeout(10000)
  page.on('pageerror', error => results.pageErrors.push(error.stack))
  page.on('console', message => { if (message.type() === 'error') results.consoleErrors.push(message.text()) })
  page.on('response', response => { if (new URL(response.url()).pathname.startsWith('/api/accounts')) results.accountRequests.push({ url: response.url(), status: response.status() }) })
  await page.goto(base, { waitUntil: 'domcontentloaded', timeout: 30000 })
  await page.locator('.nav-item[data-page="accounts"]').click()
  await page.setViewportSize({ width, height: width < 500 ? 844 : 1000 })

  await step('side panel removal submits without a stale keys entry and persists', async () => {
    const editor = await editorFor(seeded.provider.id)
    await editor.getByRole('button', { name: '查看分组 Key', exact: true }).first().click()
    const panel = editor.locator('[data-channel-panel="keys"]:visible')
    await panel.waitFor()
    const target = panel.locator('.channel-panel-list > div').filter({ hasText: 'Side remove' })
    await target.getByRole('button', { name: '移除', exact: true }).click()
    await target.waitFor({ state: 'hidden' })
    await panel.getByRole('button', { name: '关闭', exact: true }).click()
    await submit(editor.getByRole('button', { name: '保存', exact: true }), '/api/custom-providers/update', 'side-panel remove')
    await editor.waitFor({ state: 'hidden' })
    const saved = await channel(seeded.provider.id)
    assert.deepEqual(publicRows(saved).map(({ name, enabled }) => ({ name, enabled })), [{ name: 'Side keep', enabled: false }])
    assert.deepEqual(saved.keyGroups[0].accountIds, [seeded.accounts[1].id])
    await close()
  })
  if (!args.includes('--side-red')) {
    await step('single unnamed disabled group exposes reenable and persists its selected models', async () => {
      const before = await channel(disabledSeed.provider.id)
      const editor = await editorFor(disabledSeed.provider.id)
      const toggle = editor.getByRole('checkbox', { name: '启用分组', exact: true })
      assert.equal(await toggle.isVisible(), true, 'An unnamed disabled group must offer a visible reenable control')
      assert.equal(await toggle.isChecked(), false)
      await toggle.check()
      await submit(editor.getByRole('button', { name: '保存', exact: true }), '/api/custom-providers/update', 'unnamed group reenable')
      await editor.waitFor({ state: 'hidden' })
      const saved = await channel(disabledSeed.provider.id)
      assert.equal(saved.keyGroups.length, 1)
      assert.equal(saved.keyGroups[0].name, '')
      assert.equal(saved.keyGroups[0].enabled, true)
      assert.deepEqual(saved.keyGroups[0].models, ['fixture-model'])
      assert.deepEqual(publicRows(saved), publicRows(before), 'Reenabling a group must preserve individual account metadata')
      await close()
    })
    let id, initial, appended
    await step('new channel saves multiple independent names and enabled states', async () => {
      await open()
      await page.locator('#custom-name-input').fill('Browser named channel')
      await page.locator('#custom-baseurl-input').fill(upstreamUrl + '/main')
      await fillRow(page.locator('[data-key-row]:visible').first(), 'Alpha', secrets[2], false)
      await page.getByRole('button', { name: /添加另一个密钥/ }).click()
      await fillRow(page.locator('[data-key-row]:visible').nth(1), 'Beta', secrets[3], true)
      await page.getByRole('button', { name: /添加另一个密钥/ }).click()
      await page.locator('[data-key-row]:visible').nth(2).getByRole('textbox', { name: '账号名称', exact: true }).fill('Blank row must not save')
      const created = await submit(page.locator('#custom-create-button'), '/api/custom-providers', 'new named channel')
      id = created.provider.id
      await page.locator('#custom-name-input').waitFor({ state: 'hidden' })
      initial = await channel(id)
      assert.deepEqual(publicRows(initial).map(({ name, enabled }) => ({ name, enabled })), [
        { name: 'Alpha', enabled: false }, { name: 'Beta', enabled: true },
      ])
      assert.equal(initial.keyGroups.length, 1)
      assert.deepEqual(initial.keyGroups[0].models, [], 'Saving credentials must not auto-select any model')
      await page.locator('tr.acct-row').filter({ hasText: 'Beta' }).waitFor({ timeout: 30000 })
      await page.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))))
    })
    await step('append preserves old account names enabled states and group selections', async () => {
      await open(id)
      await fillRow(page.locator('[data-key-row]:visible').first(), 'Gamma', secrets[4], false)
      await submit(page.locator('#custom-existing-button'), '/api/custom-providers/update', 'append named account')
      await page.locator('#custom-existing-button').waitFor({ state: 'hidden' })
      appended = await channel(id)
      assert.deepEqual(appended.keyGroups[0], initial.keyGroups[0], 'Appending must preserve the whole original group projection')
      assert.deepEqual(publicRows(appended).map(({ name, enabled }) => ({ name, enabled })), [
        { name: 'Alpha', enabled: false }, { name: 'Beta', enabled: true }, { name: 'Gamma', enabled: false },
      ])
      await page.locator('tr.acct-row').filter({ hasText: 'Gamma' }).waitFor({ timeout: 30000 })
    })
    await step('nested editor persists explicit name and enabled edits after reload', async () => {
      const editor = await editorFor(id)
      const alpha = editor.locator(`[data-saved-key-row="${publicRows(appended)[0].accountId}"]`)
      const beta = editor.locator(`[data-saved-key-row="${publicRows(appended)[1].accountId}"]`)
      await alpha.getByRole('textbox', { name: '账号名称', exact: true }).fill('Renamed Alpha')
      await alpha.getByRole('checkbox', { name: '启用账号', exact: true }).check()
      await beta.getByRole('checkbox', { name: '启用账号', exact: true }).uncheck()
      await submit(editor.getByRole('button', { name: '保存', exact: true }), '/api/custom-providers/update', 'nested metadata edit')
      await editor.waitFor({ state: 'hidden' })
      await close()
      await page.reload()
      const saved = await channel(id)
      assert.deepEqual(publicRows(saved).map(({ name, enabled }) => ({ name, enabled })), [
        { name: 'Renamed Alpha', enabled: true }, { name: 'Beta', enabled: false }, { name: 'Gamma', enabled: false },
      ])
      const reopened = await editorFor(id)
      const row = reopened.locator(`[data-saved-key-row="${publicRows(saved)[0].accountId}"]`)
      assert.equal(await row.getByRole('textbox', { name: '账号名称', exact: true }).inputValue(), 'Renamed Alpha')
      assert.equal(await row.getByRole('checkbox', { name: '启用账号', exact: true }).isChecked(), true)
      await reopened.getByRole('button', { name: '取消', exact: true }).click()
      await close()
    })
    await step('inline removal submits and keeps remaining account metadata', async () => {
      const editor = await editorFor(id)
      const target = editor.locator(`[data-saved-key-row="${publicRows(appended)[1].accountId}"]`)
      await target.getByRole('button', { name: '移除', exact: true }).click()
      await target.waitFor({ state: 'hidden' })
      await submit(editor.getByRole('button', { name: '保存', exact: true }), '/api/custom-providers/update', 'inline remove')
      await editor.waitFor({ state: 'hidden' })
      const saved = await channel(id)
      assert.deepEqual(publicRows(saved).map(({ name, enabled }) => ({ name, enabled })), [
        { name: 'Renamed Alpha', enabled: true }, { name: 'Gamma', enabled: false },
      ])
      await close()
    })
    await step('real multiline clipboard paste retains anchor metadata and persists each edited row', async () => {
      await open()
      await page.locator('#custom-name-input').fill('Browser paste channel')
      await page.locator('#custom-baseurl-input').fill(upstreamUrl + '/paste')
      const first = page.locator('[data-key-row]:visible').first()
      await first.getByRole('textbox', { name: '账号名称', exact: true }).fill('Paste anchor')
      await first.getByRole('checkbox', { name: '启用账号', exact: true }).uncheck()
      const identity = await first.getAttribute('data-key-row')
      await context.grantPermissions(['clipboard-read', 'clipboard-write'])
      const pasted = `${secrets[5]}\n${secrets[6]}\n${secrets[5]},\n${secrets[7]}\n`
      await page.evaluate(text => navigator.clipboard.writeText(text), pasted)
      await first.locator('input[aria-label="API Key"]').focus()
      await page.keyboard.press(process.platform === 'darwin' ? 'Meta+V' : 'Control+V')
      await page.waitForFunction(() => [...document.querySelectorAll('[data-key-row]')].filter(node => node.getClientRects().length).length === 3)
      const rows = page.locator('[data-key-row]:visible')
      assert.equal(await rows.first().getAttribute('data-key-row'), identity, 'The original row identity must survive paste expansion')
      assert.equal(await rows.first().getByRole('textbox', { name: '账号名称', exact: true }).inputValue(), 'Paste anchor')
      assert.equal(await rows.first().getByRole('checkbox', { name: '启用账号', exact: true }).isChecked(), false)
      await rows.nth(1).getByRole('textbox', { name: '账号名称', exact: true }).fill('Paste second')
      await rows.nth(2).getByRole('textbox', { name: '账号名称', exact: true }).fill('Paste third')
      await rows.nth(2).getByRole('checkbox', { name: '启用账号', exact: true }).uncheck()
      const created = await submit(page.locator('#custom-create-button'), '/api/custom-providers', 'multiline paste create')
      await page.locator('#custom-name-input').waitFor({ state: 'hidden' })
      assert.deepEqual(publicRows(await channel(created.provider.id)).map(({ name, enabled, tail }) => ({ name, enabled, tail })), [
        { name: 'Paste anchor', enabled: false, tail: '3001' },
        { name: 'Paste second', enabled: true, tail: '3002' },
        { name: 'Paste third', enabled: false, tail: '3003' },
      ])
      await page.reload()
      await page.getByRole('button', { name: '刷新', exact: true }).first().click()
      await page.locator('tr.acct-row').filter({ hasText: 'Paste anchor' }).waitFor()
      await page.locator('tr.acct-row').filter({ hasText: 'Paste third' }).waitFor()
      await page.screenshot({ path: path.join(home, 'saved-account-list.png'), fullPage: true })
      assert.equal(await page.getByText(/刷新账号列表失败/).count(), 0, 'Refreshing the saved account list must not show a caught application error')
    })
  }
  assert.deepEqual(results.pageErrors, [], 'The real page must not raise render errors')
  assert.deepEqual(results.consoleErrors, [], 'The real page must not log browser errors')
} finally {
  await browser?.close()
  if (server.exitCode === null) server.kill()
  await serverExit
  await new Promise(resolve => upstream.close(resolve))
  await Promise.all([writeFile(path.join(home, 'server.log'), serverLog), writeFile(path.join(home, 'results.json'), JSON.stringify(results, null, 2))])
  console.log('Evidence:', home)
}
