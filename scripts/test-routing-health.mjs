import { completeFixtureOnboarding } from './fixtures/onboarding.mjs'
// Isolated RouteHealth management contract; only localhost fake upstreams.
import assert from 'node:assert/strict'
import { execFileSync, spawn } from 'node:child_process'
import { createHash } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, readFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { fileURLToPath } from 'node:url'

// WSL can run the Linux gateway and upstream fixture while Windows Chromium
// verifies the exact same live server through localhost forwarding.
if (process.argv[2] === '--ui-only') {
  const artifacts = await mkdtemp(path.join(os.tmpdir(), 'agent2api-routing-health-ui-'))
  await recoverThroughUi({ base: process.argv[3], adminKey: process.argv[4], sessionHeaders: { 'x-panel-token': process.argv[5] }, directory: artifacts })
  process.exit(0)
}

const executable = path.resolve(process.argv[2] || 'target/debug/agent2api-server.exe')
const uiDirectory = process.argv[3] ? path.resolve(process.argv[3]) : ''
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-routing-health-'))
const adminKey = 'isolated-health-admin', secret = 'private-health-upstream-key'
let fail = true, calls = 0, output = ''
const upstream = http.createServer(async (request, response) => {
  for await (const _ of request) { /* consume */ }
  calls++
  if (fail) {
    // A real response that closes without content is a channel failure. This
    // isolates RouteHealth from the separate 503 account-protection cooldown.
    response.writeHead(200, { 'Content-Type': 'text/event-stream' })
    response.end('data: [DONE]\n\n'); return
  }
  response.writeHead(200, { 'Content-Type': 'text/event-stream' })
  response.end(`data: ${JSON.stringify({ choices: [{ index: 0, delta: { content: 'recovered' }, finish_reason: 'stop' }] })}\n\ndata: [DONE]\n\n`)
})
upstream.listen(0, '127.0.0.1'); await once(upstream, 'listening')
const reserved = http.createServer(); reserved.listen(0, '127.0.0.1'); await once(reserved, 'listening')
const port = reserved.address().port; await new Promise(resolve => reserved.close(resolve))
const base = `http://127.0.0.1:${port}`
const child = spawn(executable, [], { windowsHide: true, cwd: directory, stdio: ['ignore', 'pipe', 'pipe'],
  env: { ...process.env, AGENT2API_PROXY_HOME: directory, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
    AGENT2API_PROXY_API_KEY: adminKey, AGENT2API_ACCOUNT_KEY: '5'.repeat(64), AGENT2API_SELF_UPDATE: '0', AGENT2API_WINDOWS_UPDATE: '0',
    AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '',
    ...(uiDirectory ? { AGENT2API_UI_DIR: uiDirectory } : {}) } })
for (const stream of [child.stdout, child.stderr]) stream.on('data', data => { output = (output + data).slice(-40000) })
const exited = once(child, 'exit')
async function request(endpoint, body, key = adminKey, method = body === undefined ? 'GET' : 'POST', extra = {}) {
  const response = await fetch(base + endpoint, { method, headers: { ...(key ? { Authorization: `Bearer ${key}` } : {}), 'Content-Type': 'application/json', ...extra },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(15000) })
  const text = await response.text(); let result; try { result = JSON.parse(text) } catch { result = text }
  return { status: response.status, body: result?.success === true ? result.data : result }
}
async function ok(...args) { const result = await request(...args); assert.equal(result.status, 200, `${args[0]}: ${JSON.stringify(result.body)}`); return result.body }
async function save(group) {
  const current = await ok('/api/routing/groups')
  return ok('/api/routing/groups', { id: group.id, group, revision: current.groups.find(row => row.group.id === group.id)?.revision ?? current.newRevision }, adminKey, 'PUT')
}
async function chat(model) { return request('/v1/chat/completions', { model, messages: [{ role: 'user', content: 'freeze fixture' }] }) }
async function recoverThroughUi({ sessionHeaders, base, adminKey, directory }) {
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright')
  const browser = await chromium.launch({ executablePath: 'C:/Program Files/Google/Chrome/Application/chrome.exe', headless: true })
  try {
    for (const width of [1440, 800, 390]) {
      const mobile = width === 390
      const context = await browser.newContext({ viewport: { width, height: mobile ? 844 : 900 }, isMobile: mobile, hasTouch: mobile, locale: 'zh-CN', extraHTTPHeaders: sessionHeaders })
      await completeFixtureOnboarding(context, base)
      await context.addInitScript(key => { localStorage.setItem('agent2api.webKey', key); localStorage.setItem('agent2api.webKey.origin', key) }, adminKey)
      const page = await context.newPage(); page.setDefaultTimeout(12000)
      if (mobile) {
        await page.goto(`${base}/m`, { waitUntil: 'domcontentloaded' })
        await page.getByRole('button', { name: '设置', exact: true }).click()
        await page.getByText('路由', { exact: true }).click()
        await page.getByRole('button', { name: '路由组', exact: true }).click()
      }
      else { await page.goto(base + '/shifufadmin', { waitUntil: 'domcontentloaded' }); await page.locator('.nav-item[data-page="routing"]').click() }
      await page.locator('[data-routing-dashboard]').waitFor()
      await page.getByRole('button', { name: '渠道冻结', exact: true }).click()
      const dialog = page.getByRole('dialog', { name: /^渠道冻结/ })
      await dialog.getByText('Health route', { exact: true }).waitFor()
      await dialog.getByText(/连续失败 2 次/).waitFor()
      const countdown = dialog.locator('b.font-mono')
      const first = await countdown.innerText(); await delay(1200)
      assert.notEqual(await countdown.innerText(), first, `${width}px countdown advances`)
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false)
      await page.screenshot({ path: path.join(directory, `health-${width}.png`), fullPage: true })
      if (mobile) {
        const responded = page.waitForResponse(response => response.url().endsWith('/api/routing/health/recover') && response.request().method() === 'POST')
        await dialog.getByRole('button', { name: '解除冻结', exact: true }).click()
        const response = await responded; assert.equal(response.status(), 200)
        await dialog.getByText('当前没有冻结渠道', { exact: true }).waitFor()
        assert((await response.json()).data.recovered)
      }
      console.log(`PASS ${width}px real channel-freeze dialog, countdown${mobile ? ' and single recovery' : ''}`)
      await context.close()
    }
    console.log(`UI artifacts: ${directory}`)
    return { recovered: true }
  } finally { await browser.close() }
}
async function verifyUi(sessionHeaders) {
  if (process.platform !== 'linux' || !process.env.ROUTING_UI_NODE) return recoverThroughUi({ sessionHeaders, base, adminKey, directory })
  const windowsPath = value => execFileSync('wslpath', ['-w', value], { encoding: 'utf8' }).trim()
  const log = path.join(path.dirname(executable), `routing-health-ui-${port}.log`)
  const quote = value => `'${value.replaceAll("'", "''")}'`
  // Redirect in Windows so Node receives native file handles (WSL inherited
  // pipe handles can surface EISDIR before the first module is loaded).
  const environment = process.env.PLAYWRIGHT_MODULE ? `$env:PLAYWRIGHT_MODULE = ${quote(process.env.PLAYWRIGHT_MODULE)}; ` : ''
  const command = `${environment}& ${[windowsPath(process.env.ROUTING_UI_NODE), windowsPath(fileURLToPath(import.meta.url)), '--ui-only', base, adminKey, sessionHeaders['x-panel-token']].map(quote).join(' ')} *> ${quote(windowsPath(log))}; exit $LASTEXITCODE`
  const runner = spawn('/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', command], { stdio: 'ignore' })
  const [status] = await once(runner, 'exit')
  const bytes = await readFile(log)
  process.stdout.write(bytes[0] === 0xff && bytes[1] === 0xfe ? bytes.subarray(2).toString('utf16le') : bytes.toString('utf8'))
  assert.equal(status, 0, 'Windows Chromium verified the live Linux gateway')
  return { recovered: true }
}
try {
  let ready = false
  for (let i = 0; i < 120; i++) { if (child.exitCode !== null) throw new Error(`Server exited ${child.exitCode}`); try { await ok('/api/routing/groups'); ready = true; break } catch {} await delay(250) }
  assert(ready, 'gateway started')
  const created = await ok('/api/custom-providers', { name: 'Health fixture', protocol: 'chat_completions', baseUrl: `http://127.0.0.1:${upstream.address().port}/v1`,
    keyGroups: [{ id: 'keys', name: 'Health Keys', apiKeys: [secret, 'private-health-other-key'], models: ['gpt-4.1'], enabled: true }] })
  const member = { id: 'member-health', provider: created.provider.id, model: 'gpt-4.1', accounts: [], accountScope: 'all', included: true }
  const group = { id: 'health-route', name: 'Health route', model: 'group/health-route', strategy: 'order', sticky: 'session', members: [member], patience: -1, context: 0 }
  await save(group)
  await chat(group.model)
  // Channel retry may reach the second Key in the same request. A second call
  // also proves that already frozen channels do not dispatch again.
  await chat(group.model)
  const listed = await ok(`/api/routing/health?model=${encodeURIComponent(group.model)}`)
  assert.equal(listed.entries.length, 1, 'two failures expose one member freeze across both Keys')
  const entry = listed.entries[0]
  assert.equal(entry.failures, 2); assert(entry.frozenUntil > listed.now)
  assert.equal(entry.groupId, group.id); assert.equal(entry.groupName, group.name)
  assert.equal(entry.model, group.model); assert.equal(entry.memberId, member.id)
  assert.equal(entry.provider, created.provider.id); assert.equal(entry.upstreamModel, 'gpt-4.1')
  assert.match(entry.id, /^[a-f0-9]{64}$/)
  const serialized = JSON.stringify(listed)
  for (const value of [secret, 'private-health-other-key', ...created.accounts.map(account => account.id), '\\u0000']) {
    assert(!serialized.includes(value), `freeze listing must not expose ${value}`)
  }
  assert.deepEqual((await ok('/api/routing/health?model=other-public-route')).entries, [])
  const before = calls; await chat(group.model); assert.equal(calls, before, 'frozen member does not dispatch')
  console.log('PASS real two-failure freeze, safe member projection and scope filtering')
  await ok('/api/keys', { name: 'restricted', key: 'restricted-health', allowedModels: [group.model] })
  await ok('/api/keys', { name: 'provider restricted', key: 'provider-restricted-health', allowedProviders: [created.provider.id] })
  await ok('/api/keys', { name: 'group restricted', key: 'group-restricted-health', allowedRoutingGroups: [group.id] })
  await ok('/api/keys', { name: 'account restricted', key: 'account-restricted-health', allowedAccounts: [created.accounts[0].id] })
  for (const [endpoint, body] of [['/api/routing/health', undefined], ['/api/routing/health/recover', { id: entry.id, model: group.model }]]) {
    assert.equal((await request(endpoint, body, 'restricted-health')).status, 403)
    assert.equal((await request(endpoint, body, 'provider-restricted-health')).status, 403)
    assert.equal((await request(endpoint, body, 'group-restricted-health')).status, 403)
    assert.equal((await request(endpoint, body, 'account-restricted-health')).status, 403)
    assert.equal((await request(endpoint, body, '')).status, 401)
    assert.equal((await request(endpoint, body, 'invalid-health')).status, 401)
  }
  assert.equal((await request('/api/routing/health/recover', { id: entry.id, model: 'other-public-route' })).status, 404)
  assert.equal((await request('/api/routing/health/recover', { all: true })).status, 400)
  assert.equal((await request('/api/routing/health/recover', { id: member.id, model: group.model })).status, 400)
  console.log('PASS restricted Key, anonymous, invalid credential and exact-scope protection')
  // Use the same public proof-of-work challenge as the login UI; keep the
  // isolated server's default captcha setting and production checks intact.
  const challenge = await ok('/api/panel/captcha', undefined, '')
  let answer
  for (let number = 0; number <= challenge.maxnumber; number++) {
    if (createHash('sha256').update(`${challenge.salt}${number}`).digest('hex') === challenge.challenge) { answer = number; break }
  }
  assert.notEqual(answer, undefined, 'server-issued ALTCHA challenge has a solution')
  const captcha = Buffer.from(JSON.stringify({ ...challenge, number: answer })).toString('base64')
  const session = await ok('/api/panel/setup', { username: 'health-admin', password: 'isolated-health-password', captcha }, adminKey, 'POST', { 'x-panel-auth-mode': 'body' })
  assert.equal(typeof session.accessToken, 'string')
  const sessionHeaders = { 'x-panel-token': session.accessToken }
  assert.equal((await ok('/api/routing/health', undefined, 'restricted-health', 'GET', sessionHeaders)).entries.length, 1, 'administrator session manages freezes even when selected model Key is restricted')
  const recovered = uiDirectory ? await verifyUi(sessionHeaders) : await ok('/api/routing/health/recover', { id: entry.id, model: group.model }, 'restricted-health', 'POST', sessionHeaders)
  assert.equal(recovered.recovered, true); assert.equal(calls, before, 'manual recovery never replays requests')
  assert.deepEqual((await ok('/api/routing/health')).entries, [])
  await chat(group.model); await chat(group.model)
  const fresh = (await ok('/api/routing/health')).entries[0]; assert(fresh); assert.notEqual(fresh.id, entry.id)
  assert.equal((await request('/api/routing/health/recover', { id: entry.id, model: group.model })).status, 409)
  assert.equal((await ok('/api/routing/health')).entries.length, 1, 'stale recovery does not remove a new freeze')
  await ok('/api/routing/health/recover', { id: fresh.id, model: group.model }); fail = false
  assert.equal((await chat(group.model)).status, 200)
  console.log('PASS recovery clears failure chain, new generation rejects stale recovery and traffic resumes')
} catch (error) { console.error(output); throw error }
finally { child.kill(); await Promise.race([exited, delay(5000)]); upstream.closeAllConnections(); await new Promise(resolve => upstream.close(resolve)) }
