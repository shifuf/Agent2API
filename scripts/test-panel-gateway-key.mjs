import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { DatabaseSync } from 'node:sqlite'
import { setTimeout as delay } from 'node:timers/promises'
import { completeFixtureOnboarding } from './fixtures/onboarding.mjs'

const executable = resolve(process.argv[2])
const split = process.argv.includes('--split')
const allowNoKey = process.argv.includes('--allow-no-key')
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright')
const reservations = Array.from({ length: split ? 2 : 1 }, () => createServer().listen(0, '127.0.0.1'))
await Promise.all(reservations.map(reservation => once(reservation, 'listening')))
const [port, panelPort = port] = reservations.map(reservation => reservation.address().port)
await Promise.all(reservations.map(reservation => new Promise(resolve => reservation.close(resolve))))
assert.notEqual(port, 3065)
assert.notEqual(panelPort, 3065)

const directory = await mkdtemp(join(tmpdir(), 'agent2api-panel-gateway-key-'))
const gateway = `http://127.0.0.1:${port}`
const base = `http://127.0.0.1:${panelPort}`
const origins = split ? [gateway, base] : [base]
const admin = base + '/shifufadmin'
const gatewayKey = randomUUID()
const gatewayHeader = { 'x-api-key': gatewayKey }
const credentials = { username: 'key-fixture-admin', password: randomUUID() + 'Aa!' }
const env = {
  ...process.env,
  AGENT2API_HOST: '127.0.0.1',
  AGENT2API_PROXY_HOME: directory,
  AGENT2API_PROXY_PORT: String(port),
  AGENT2API_PROXY_API_KEY: gatewayKey,
  AGENT2API_UI_DIR: resolve(import.meta.dirname, '../desktop-tauri/ui'),
  AGENT2API_CAPTCHA_ENABLED: '0',
  AGENT2API_SELF_UPDATE: '0',
  AGENT2API_WINDOWS_UPDATE: '0',
}
for (const name of ['AGENT2API_PANEL_PORT', 'AGENT2API_ALLOW_NO_KEY', 'WORKBUDDY_PROXY_API_KEY', 'AGENT2API_ADMIN_USER', 'AGENT2API_ADMIN_PASSWORD', 'AGENT2API_ADMIN_PASSWORD_HASH']) delete env[name]
if (split) env.AGENT2API_PANEL_PORT = String(panelPort)
if (allowNoKey) {
  delete env.AGENT2API_PROXY_API_KEY
  env.AGENT2API_ALLOW_NO_KEY = '1'
}

let server, exited, browser
async function startGateway() {
  server = spawn(executable, [], { cwd: directory, env, windowsHide: true, stdio: 'ignore' })
  exited = once(server, 'exit')
  for (let attempt = 0; attempt < 100; attempt++) {
    if (server.exitCode !== null) throw new Error(`Fixture gateway exited with ${server.exitCode}`)
    const ready = await Promise.all(origins.map(origin => fetch(origin + '/health').catch(() => null)))
    if (ready.every(response => response?.ok)) return
    await delay(100)
  }
  throw new Error('Fixture gateway did not become ready')
}

async function stopGateway() {
  if (!server) return
  if (server.exitCode === null) server.kill()
  await exited
  server = null
  // A launcher can exit while its gateway child is still draining.
  for (let attempt = 0; attempt < 100; attempt++) {
    const listeners = await Promise.all(origins.map(origin => fetch(origin + '/health').catch(() => null)))
    if (listeners.every(response => response === null)) return
    await delay(100)
  }
  throw new Error('Fixture gateway listeners did not stop')
}

async function submitKey(page, key) {
  await page.locator('#gateway-key').fill(key)
  const verification = page.waitForResponse(response => new URL(response.url()).pathname === '/api/panel/key/verify')
  await page.locator('#gateway-key-submit').click()
  return verification
}

async function register(page) {
  const password = page.locator('#password[autocomplete="new-password"]')
  await password.waitFor()
  await page.locator('#username').fill(credentials.username)
  await password.fill(credentials.password)
  const setup = page.waitForResponse(response => new URL(response.url()).pathname === '/api/panel/setup' && response.request().method() === 'POST')
  await page.locator('#submit').click()
  assert.equal((await setup).status(), 200)
  await page.locator('.nav-item[data-page="settings"]').waitFor()
}

async function resetAdmin() {
  // Wait for the WSL gateway to finish closing its SQLite files on the shared drive.
  const retryableErrors = [5, 1546] // SQLITE_BUSY, SQLITE_IOERR_TRUNCATE
  for (let attempt = 0; ; attempt++) {
    let database
    try {
      database = new DatabaseSync(join(directory, 'agent2api.db'))
      const removed = database.prepare('DELETE FROM kv WHERE key=?').run('panelAdmin')
      assert.equal(removed.changes, 1)
      return
    } catch (error) {
      if (attempt >= 50 || !retryableErrors.includes(error.errcode)) throw error
    } finally {
      database?.close()
    }
    await delay(100)
  }
}

async function checkPublicSetup(page) {
  const status = await fetch(base + '/api/panel/status')
  const { registered, keyLoginRequired } = (await status.json()).data
  assert.equal(registered, false)
  assert.equal(keyLoginRequired, false)
  await page.goto(admin)
  await page.locator('.nav-item[data-page="settings"]').waitFor()
  await page.goto(admin + '?setup=1')
  await register(page)
  assert.equal((await fetch(base + '/api/session')).status, 401)
  console.log(`PASS ${split ? 'split' : 'combined'} ports: explicit setup and administrator registration with AGENT2API_ALLOW_NO_KEY=1`)
}

async function checkLoginRouteMatrix() {
  const expected = [
    ['/', 200],
    ['/shifufadmin', 200],
    ['/login', 404],
    ['/login.html', 404],
    ['/login/', 404],
    ['/LOGIN.html', 404],
    ['/shifufadmin/login', 404],
    ['/shifufadmin/login.html', 404],
    ['/shifufadmin/', 404],
    ['/shifufadmin.html', 404],
    ['/index', 404],
    ['/index.html', 404],
    ['/INDEX.html', 404],
    ['/m', allowNoKey ? 200 : 302],
    ['/m.html', allowNoKey ? 200 : 302],
    ['/m/', 404],
    ['/M.html', 404],
  ]

  for (const [path, status] of expected) {
    const response = await fetch(base + path, { redirect: 'manual' })
    assert.equal(response.status, status, `GET ${path}`)
    const head = await fetch(base + path, { method: 'HEAD', redirect: 'manual' })
    assert.equal(head.status, status, `HEAD ${path}`)
    assert.equal(await head.text(), '', `HEAD ${path} must not return a body`)
  }
  console.log(`PASS ${split ? 'split' : 'combined'} ports: GET/HEAD route matrix, canonical administrator and mobile entry paths, blocked login and static panel aliases`)
}

async function checkGatewayKey(page) {
  const context = page.context()
  const keyForm = page.locator('#gateway-key-form')

  assert.equal((await page.goto(base + '/')).status(), 200)
  assert.ok(!(await page.content()).includes('/shifufadmin'))
  await page.goto(admin)
  await keyForm.waitFor()
  assert.equal(page.url(), admin)
  const setupPath = await page.locator('#panel-login-switch').getAttribute('href')
  assert.equal(setupPath, '/shifufadmin?setup=1')
  assert.equal(await page.locator('.nav-item[data-page="settings"]').count(), 0)
  assert.equal((await fetch(base + '/api/session')).status, 401)
  assert.equal((await fetch(base + '/api/panel/key/verify')).status, 401)
  const limitedResponse = await fetch(base + '/api/keys', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'x-api-key': gatewayKey },
    body: JSON.stringify({ name: 'Restricted fixture Key', allowedModels: ['fixture-model'] }),
  })
  assert.ok(limitedResponse.ok)
  const limitedKey = (await limitedResponse.json()).data.created.key
  assert.equal((await submitKey(page, limitedKey)).status(), 401)
  assert.equal((await submitKey(page, randomUUID())).status(), 401)
  await page.locator('#gateway-key-error').filter({ hasText: /\S/ }).waitFor()
  assert.equal(page.url(), admin)

  const verified = await submitKey(page, gatewayKey)
  assert.equal(verified.status(), 200)
  const verification = await fetch(base + '/api/panel/key/verify', { headers: gatewayHeader })
  assert.equal(verification.status, 200)
  assert.deepEqual(await verification.json(), { success: true, data: { valid: true } })
  assert.equal((await fetch(base + '/api/session', { headers: gatewayHeader })).status, 200)
  await page.locator('.nav-item[data-page="settings"]').waitFor()
  await page.reload()
  await page.locator('.nav-item[data-page="settings"]').waitFor()

  assert.equal(await page.evaluate(() => localStorage.getItem('agent2api.webKey')), gatewayKey)
  await page.locator('.nav-item[data-page="settings"]').click()
  await page.locator('#settings-nav [data-cat="account"]').click()
  const logout = page.waitForResponse(response => response.url() === base + '/api/panel/logout' && response.request().method() === 'POST')
  await page.locator('#btn-panel-logout').click()
  assert.equal((await logout).status(), 200)
  await keyForm.waitFor()
  const loggedOutUrl = new URL(page.url())
  assert.equal(loggedOutUrl.origin + loggedOutUrl.pathname, admin)
  assert.ok([null, '/shifufadmin'].includes(loggedOutUrl.searchParams.get('next')))
  assert.equal(await page.evaluate(() => localStorage.getItem('agent2api.webKey')), null)
  await page.reload()
  await keyForm.waitFor()
  assert.equal(await page.locator('.nav-item[data-page="settings"]').count(), 0)
  assert.equal(await page.locator('#gateway-key').inputValue(), '')
  assert.equal((await submitKey(page, gatewayKey)).status(), 200)
  await page.locator('.nav-item[data-page="settings"]').waitFor()

  const mobile = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
  const mobilePage = await mobile.newPage()
  await mobilePage.goto(base + '/m')
  await mobilePage.locator('#gateway-key-form').waitFor()
  assert.equal(mobilePage.url(), admin + '?next=%2Fm')
  assert.equal((await submitKey(mobilePage, gatewayKey)).status(), 200)
  await mobilePage.waitForURL(url => url.origin === base && url.pathname === '/m')
  await mobilePage.getByRole('navigation', { name: /^(主导航|Main navigation)$/i }).waitFor()
  await mobilePage.reload()
  await mobilePage.waitForURL(url => url.origin === base && url.pathname === '/m')
  await mobilePage.getByRole('navigation', { name: /^(主导航|Main navigation)$/i }).waitFor()
  await mobile.close()

  await page.goto(base + setupPath)
  await register(page)
  assert.equal((await fetch(base + '/api/panel/key/verify', { headers: gatewayHeader })).status, 401)
  await context.clearCookies()
  await page.evaluate(() => localStorage.removeItem('agent2api.panelAuth'))
  await page.goto(admin)
  await page.locator('#password[autocomplete="current-password"]').waitFor()
  assert.equal(await keyForm.isVisible(), false, 'a retained gateway Key cannot sign in once an administrator is registered')
  assert.equal(await page.evaluate(() => localStorage.getItem('agent2api.webKey')), gatewayKey)

  await stopGateway()
  await resetAdmin()
  await startGateway()
  await page.goto(admin + '?setup=1')
  await register(page)
  console.log(`PASS ${split ? 'split' : 'combined'} ports: public home, missing/invalid/restricted Keys, Key sign-in, logout, reload and sign-in again, mobile redirect, administrator registration and reset with a retained Key`)
}

try {
  await startGateway()
  await checkLoginRouteMatrix()
  if (split) {
    assert.equal((await fetch(gateway + '/v1/models')).status, 200)
    for (const path of ['/shifufadmin', '/m', '/api/panel/key/verify']) {
      const response = await fetch(gateway + path, { headers: gatewayHeader, redirect: 'manual' })
      assert.equal(response.status, 404, `${path} must be absent from the gateway port`)
    }
    assert.equal((await fetch(base + '/v1/models', { redirect: 'manual' })).status, 404)
  }
  browser = await chromium.launch({ headless: true, executablePath: process.env.BROWSER_EXECUTABLE })
  const context = await browser.newContext()
  await completeFixtureOnboarding(context, base)
  const page = await context.newPage()
  if (allowNoKey) await checkPublicSetup(page)
  else await checkGatewayKey(page)
} finally {
  await browser?.close()
  await stopGateway()
  await rm(directory, { recursive: true, force: true, maxRetries: 4 })
}
