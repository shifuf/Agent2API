import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { randomUUID } from 'node:crypto'
import { once } from 'node:events'
import { mkdtemp, rm } from 'node:fs/promises'
import { createRequire } from 'node:module'
import { createServer } from 'node:net'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'
import { completeFixtureOnboarding } from './fixtures/onboarding.mjs'
import { createFixturePanelSession } from './fixtures/panel-session.mjs'
import { isolateUpdateNotice } from './fixtures/update-notice.mjs'

assert.ok(process.argv[2], 'Pass the candidate server executable')
const executable = resolve(process.argv[2])
const scenario = process.argv.find(value => value.startsWith('--scenario='))?.split('=')[1]
const cases = scenario ? [scenario] : ['http503', 'network', 'success']
assert.ok(cases.every(value => ['http503', 'network', 'success'].includes(value)))
const split = process.argv.includes('--split')
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright')
const reservations = Array.from({ length: split ? 2 : 1 }, () => createServer().listen(0, '127.0.0.1'))
await Promise.all(reservations.map(reservation => once(reservation, 'listening')))
const [port, panelPort = port] = reservations.map(reservation => reservation.address().port)
await Promise.all(reservations.map(reservation => new Promise(resolve => reservation.close(resolve))))
assert.notEqual(port, 3065)
assert.notEqual(panelPort, 3065)

const directory = await mkdtemp(join(tmpdir(), 'agent2api-mobile-logout-'))
const gateway = `http://127.0.0.1:${port}`
const base = `http://127.0.0.1:${panelPort}`
const origins = split ? [gateway, base] : [base]
const gatewayKey = randomUUID()
const credentials = { username: 'mobile-logout-fixture', password: randomUUID() + 'Aa!' }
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

let server, exited, browser
async function startGateway() {
  server = spawn(executable, [], { cwd: directory, env, windowsHide: true, stdio: 'ignore' })
  exited = once(server, 'exit')
  for (let attempt = 0; attempt < 150; attempt++) {
    if (server.exitCode !== null) throw new Error(`Fixture gateway exited with ${server.exitCode}`)
    const responses = await Promise.all(origins.map(origin => fetch(origin + '/health').catch(() => null)))
    if (responses.every(response => response?.ok)) return
    await delay(100)
  }
  throw new Error('Fixture gateway did not become ready')
}

async function stopGateway() {
  if (!server) return
  if (server.exitCode === null) server.kill()
  await exited
  server = null
  // A Windows launcher can exit while its WSL gateway is still draining.
  for (let attempt = 0; attempt < 150; attempt++) {
    const responses = await Promise.all(origins.map(origin => fetch(origin + '/health').catch(() => null)))
    if (responses.every(response => response === null)) return
    await delay(100)
  }
  throw new Error('Fixture gateway listeners did not stop')
}

async function storedCredentials(page) {
  return page.evaluate(() => Object.fromEntries(
    Object.entries(localStorage).filter(([name, value]) => {
      if (name.startsWith('agent2api.webKey')) return true
      try {
        const parsed = JSON.parse(value)
        return parsed && typeof parsed === 'object' && 'expiresAt' in parsed
      } catch {
        return false
      }
    }),
  ))
}

async function assertLoggedOut(context, page, credentialNames, cookieName) {
  await page.waitForURL(base + '/shifufadmin?next=%2Fm')
  await page.locator('#password[autocomplete="current-password"]').waitFor()
  assert.equal(await page.locator('.nav-item[data-page="settings"]').count(), 0)
  assert.ok(!(await context.cookies(base)).some(cookie => cookie.name === cookieName))
  const credentials = await storedCredentials(page)
  for (const name of credentialNames) assert.equal(credentials[name], undefined, `Logout must clear ${name}`)
  assert.equal((await context.request.get(base + '/api/session')).status(), 401)
}

async function checkLogout(scenario, cookieName) {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, locale: 'zh-CN',
  })
  try {
    await completeFixtureOnboarding(context, base)
    await isolateUpdateNotice(context)
    const page = await context.newPage()
    await page.goto(base + '/shifufadmin?next=%2Fm')
    await page.locator('#username').fill(credentials.username)
    await page.locator('#password[autocomplete="current-password"]').fill(credentials.password)
    const login = page.waitForResponse(response => new URL(response.url()).pathname === '/api/panel/login' && response.request().method() === 'POST')
    await page.locator('#submit').click()
    assert.equal((await login).status(), 200)
    await page.waitForURL(base + '/m')
    const navigation = page.getByRole('navigation', { name: /^(主导航|Main navigation)$/i })
    await navigation.waitFor()
    await navigation.getByText('设置', { exact: true }).click()
    const logoutButton = page.getByRole('button', { name: /退出当前网关登录/ })
    await logoutButton.waitFor()
    await page.evaluate(key => localStorage.setItem('agent2api.webKey.origin', key), gatewayKey)
    const beforeCredentials = await storedCredentials(page)
    assert.equal(beforeCredentials['agent2api.webKey.origin'], gatewayKey)
    assert.ok(Object.keys(beforeCredentials).some(name => !name.startsWith('agent2api.webKey')), 'Real login must store its session expiry')
    const beforeCookie = (await context.cookies(base)).find(cookie => cookie.name === cookieName)
    assert.ok(beforeCookie, 'Real mobile login must set its session Cookie')

    if (scenario !== 'success') {
      const interceptLogout = async route => {
        if (scenario === 'http503') {
          await route.fulfill({ status: 503, json: { success: false, error: { message: '网关暂不可用（HTTP 503）' } } })
        } else {
          await route.abort('failed')
        }
      }
      await page.route('**/api/panel/logout', interceptLogout)
      const failedRequest = scenario === 'http503'
        ? page.waitForResponse(response => new URL(response.url()).pathname === '/api/panel/logout')
        : page.waitForEvent('requestfailed', request => new URL(request.url()).pathname === '/api/panel/logout')
      await logoutButton.click()
      await failedRequest
      await page.waitForFunction(() => location.pathname !== '/m' || Boolean(document.querySelector('.fc-toast.tone-danger')))
      assert.equal(new URL(page.url()).pathname, '/m', `${scenario} must keep the mobile settings page open`)
      await page.locator('.fc-list-subtitle').filter({ hasText: /退出失败.*重试/ }).waitFor()
      if (scenario === 'http503') await page.locator('.fc-list-subtitle').filter({ hasText: /HTTP 503/ }).waitFor()
      assert.deepEqual(await storedCredentials(page), beforeCredentials, `${scenario} must preserve stored credentials`)
      assert.equal((await context.cookies(base)).find(cookie => cookie.name === cookieName)?.value, beforeCookie.value)
      assert.equal((await context.request.get(base + '/api/session')).status(), 200, 'The same browser session must remain usable')
      assert.equal(await page.locator('.nav-item[data-page="settings"]').count(), 0)
      await navigation.waitFor()
      await page.unroute('**/api/panel/logout', interceptLogout)
    }

    const logout = page.waitForResponse(response => new URL(response.url()).pathname === '/api/panel/logout' && response.request().method() === 'POST')
    await logoutButton.click()
    assert.equal((await logout).status(), 200)
    await assertLoggedOut(context, page, Object.keys(beforeCredentials), cookieName)
    await page.reload()
    await assertLoggedOut(context, page, Object.keys(beforeCredentials), cookieName)
    console.log(`PASS ${split ? 'split' : 'combined'} ports: ${scenario}, ${scenario === 'success' ? 'successful logout' : 'failure preserves mobile settings and credentials, retry succeeds'}, refresh stays logged out`)
  } finally {
    await context.close()
  }
}

try {
  await startGateway()
  const session = await createFixturePanelSession(base, credentials)
  browser = await chromium.launch({ headless: true, executablePath: process.env.BROWSER_EXECUTABLE })
  for (const scenario of cases) await checkLogout(scenario, session.cookie.name)
} finally {
  await browser?.close()
  await stopGateway()
  await rm(directory, { recursive: true, force: true, maxRetries: 4 })
}
