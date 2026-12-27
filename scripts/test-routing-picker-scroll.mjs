import { completeFixtureOnboarding } from './fixtures/onboarding.mjs'
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { mkdtemp, writeFile } from 'node:fs/promises'
import { createRequire } from 'node:module'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const require = createRequire(import.meta.url)
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || 'playwright')
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-routing-scroll-'))
const executable = path.resolve(process.argv[2] || 'target/debug/agent2api-server.exe')
const baseUi = path.resolve(process.argv[3] || 'desktop-tauri/ui')
const adminKey = 'isolated-scroll-admin'
const models = Array.from({ length: 70 }, (_, index) => `wire-model-${String(index + 1).padStart(3, '0')}`)
const upstream = http.createServer((request, response) => { response.setHeader('Content-Type', 'application/json'); response.end(JSON.stringify({ data: models.map(id => ({ id, object: 'model' })) })) })
upstream.listen(0, '127.0.0.1'); await once(upstream, 'listening')
const reserved = http.createServer(); reserved.listen(0, '127.0.0.1'); await once(reserved, 'listening')
const port = reserved.address().port; await new Promise(resolve => reserved.close(resolve))
const base = `http://127.0.0.1:${port}`
const server = spawn(executable, [], { windowsHide: true, cwd: directory, stdio: ['ignore', 'pipe', 'pipe'], env: { ...process.env,
  AGENT2API_UI_DIR: baseUi, AGENT2API_PROXY_HOME: directory, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
  AGENT2API_PROXY_API_KEY: adminKey, AGENT2API_ACCOUNT_KEY: '6'.repeat(64), AGENT2API_SELF_UPDATE: '0', AGENT2API_WINDOWS_UPDATE: '0',
  AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '' } })
let output = '', browser, activePage
const browserErrors = []
for (const stream of [server.stdout, server.stderr]) stream.on('data', data => { output = (output + data).slice(-40000) })
const exited = once(server, 'exit')
async function api(endpoint, body) {
  const response = await fetch(base + endpoint, { method: body ? 'POST' : 'GET', headers: { 'x-api-key': adminKey, 'Content-Type': 'application/json' }, ...(body ? { body: JSON.stringify(body) } : {}) })
  const result = await response.json(); assert(response.ok, `${endpoint}: ${JSON.stringify(result)}`); return result.data ?? result
}
async function geometry(page) {
  return page.locator('.routing-create-dialog').evaluate(dialog => {
    const body = dialog.querySelector('[data-slot="dialog-body"]'), list = dialog.querySelector('.routing-picker-list')
    const rect = element => { const r = element.getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height, bottom: r.bottom } }
    return { dialog: rect(dialog), body: rect(body), list: rect(list), bodyOverflow: getComputedStyle(body).overflowY,
      listScrollTop: list.scrollTop, listScrollHeight: list.scrollHeight, listClientHeight: list.clientHeight,
      bottom: rect(list.lastElementChild), innerHeight: innerHeight }
  })
}
try {
  let ready = false
  for (let i = 0; i < 120; i++) { if (server.exitCode !== null) throw new Error(`Server exited ${server.exitCode}`); try { await api('/api/routing/groups'); ready = true; break } catch {} await delay(250) }
  assert(ready, 'gateway ready')
  await api('/api/custom-providers', { name: 'Scroll source', protocol: 'chat_completions', baseUrl: `http://127.0.0.1:${upstream.address().port}/v1`,
    keyGroups: [{ id: 'models', name: 'Models', apiKeys: ['private-scroll-key'], models, enabled: true }] })
  browser = await chromium.launch({ executablePath: 'C:/Program Files/Google/Chrome/Application/chrome.exe', headless: true, args: ['--disable-gpu'] })
  for (const width of (process.env.ROUTING_TEST_WIDTHS || '1440,800,390').split(',').map(Number)) {
    const mobile = width === 390
    const context = await browser.newContext({ viewport: { width, height: mobile ? 844 : 900 }, isMobile: mobile, hasTouch: mobile, locale: 'zh-CN' })
    await completeFixtureOnboarding(context, base)
    await context.addInitScript(key => { localStorage.setItem('agent2api.webKey', key); localStorage.setItem('agent2api.webKey.origin', key) }, adminKey)
    const page = await context.newPage(); activePage = page; page.setDefaultTimeout(10000)
    page.on('pageerror', error => browserErrors.push(String(error)))
    if (mobile) {
      await page.goto(`${base}/m`, { waitUntil: 'domcontentloaded' })
      await page.getByRole('button', { name: '设置', exact: true }).click()
      await page.getByText('路由', { exact: true }).click()
      await page.getByRole('button', { name: '路由组', exact: true }).click()
    }
    else { await page.goto(base + '/shifufadmin', { waitUntil: 'domcontentloaded' }); await page.locator('.nav-item[data-page="routing"]').click() }
    await page.locator('[data-routing-dashboard]').waitFor()
    await page.getByRole('button', { name: '新建路由组', exact: true }).click()
    const dialog = page.getByRole('dialog', { name: '新建路由组', exact: true })
    await dialog.getByRole('checkbox').last().waitFor()
    assert.equal(await dialog.getByRole('checkbox').count(), 70)
    await dialog.getByRole('textbox', { name: '组名', exact: true }).fill('Scroll route')
    await dialog.getByRole('textbox', { name: '对外模型 ID', exact: true }).fill(`scroll-${width}`)
    const list = dialog.locator('.routing-picker-list')
    await list.scrollIntoViewIfNeeded()
    const before = await geometry(page)
    const x = before.list.x + before.list.width / 2
    const y = Math.min(before.list.y + before.list.height / 2, before.body.bottom - 18)
    if (mobile) {
      const cdp = await context.newCDPSession(page)
      // Real trusted touch input, no scrollTop assignment or DOM event mock.
      for (let gesture = 0; gesture < 100; gesture++) {
        const current = await geometry(page)
        if (current.listScrollTop >= current.listScrollHeight - current.listClientHeight - 2) break
        const start = Math.min(current.list.y + current.list.height - 12, current.body.bottom - 12)
        const distance = Math.min(180, current.list.height - 24)
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x, y: start, radiusX: 2, radiusY: 2 }] })
        for (let move = 1; move <= 5; move++) {
          await cdp.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x, y: start - distance * move / 5, radiusX: 2, radiusY: 2 }] })
          await delay(16)
        }
        await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] })
        await delay(50)
      }
    } else { await page.mouse.move(x, y); await page.mouse.wheel(0, 20000); await delay(350) }
    const after = await geometry(page)
    await writeFile(path.join(directory, `geometry-${width}.json`), JSON.stringify({ before, after }, null, 2))
    await page.screenshot({ path: path.join(directory, `picker-${width}.png`), fullPage: true })
    assert(after.listScrollTop > before.listScrollTop, `${width}px ${mobile ? 'touch' : 'wheel'} moves model list: ${JSON.stringify({ before, after })}`)
    const center = { x: after.bottom.x + after.bottom.width / 2, y: after.bottom.y + after.bottom.height / 2 }
    const hit = await page.evaluate(({ x, y }) => !!document.elementFromPoint(x, y)?.closest('.routing-choice-row'), center)
    assert(hit, `${width}px bottom model must be reachable without hidden clipping: ${JSON.stringify(after)}`)
    const last = dialog.getByRole('checkbox').last()
    assert.equal(await dialog.locator('.routing-choice-copy > code').last().innerText(), 'wire-model-070', 'last row is the independently configured final model')
    await last.check(); assert(await last.isChecked())
    assert(await dialog.getByRole('button', { name: '创建草稿', exact: true }).isVisible())
    console.log(`PASS ${width}px ${mobile ? 'touch' : 'wheel'} scroll reaches and selects last model; footer accessible`)
    await context.close()
  }
  console.log(`Artifacts: ${directory}`)
} catch (error) {
  await activePage?.screenshot({ path: path.join(directory, 'failed.png'), fullPage: true }).catch(() => {})
  if (activePage) await writeFile(path.join(directory, 'failed.aria.txt'), await activePage.locator('body').ariaSnapshot().catch(() => ''))
  await writeFile(path.join(directory, 'browser-errors.json'), JSON.stringify(browserErrors, null, 2))
  console.error(`Artifacts: ${directory}\nBrowser errors: ${JSON.stringify(browserErrors)}\n${output}`); throw error
}
finally { await browser?.close(); server.kill(); await Promise.race([exited, delay(5000)]); upstream.closeAllConnections(); await new Promise(resolve => upstream.close(resolve)) }
