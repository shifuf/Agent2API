// Add-account rendering and channel panels against a disposable gateway.
// PLAYWRIGHT_MODULE=/path/to/playwright node scripts/test-add-account-ui.mjs SERVER
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { createRequire } from 'node:module'
import { mkdtemp, mkdir, writeFile } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { randomUUID } from 'node:crypto'
import { createFixturePanelSession, installFixturePanelSession } from './fixtures/panel-session.mjs'
import { isolateUpdateNotice } from './fixtures/update-notice.mjs'

const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright')
const home = await mkdtemp(path.join(os.tmpdir(), 'agent2api-add-account-ui-'))
const profile = path.join(home, 'profile')
await mkdir(profile)
const key = randomUUID()
const upstream = http.createServer((request, response) => {
  assert.equal(request.url, '/v1/models')
  response.setHeader('Content-Type', 'application/json')
  response.end(JSON.stringify({ data: [{ id: 'fixture-model', object: 'model' }] }))
})
await new Promise(resolve => upstream.listen(0, '127.0.0.1', resolve))
const reservation = http.createServer()
await new Promise(resolve => reservation.listen(0, '127.0.0.1', resolve))
const port = reservation.address().port
await new Promise(resolve => reservation.close(resolve))
const base = `http://127.0.0.1:${port}`
const env = { ...process.env, AGENT2API_PROXY_HOME: home, AGENT2API_HOST: '127.0.0.1',
  AGENT2API_PROXY_PORT: String(port), AGENT2API_PROXY_API_KEY: key, AGENT2API_ACCOUNT_KEY: '7'.repeat(64),
  AGENT2API_UI_DIR: path.resolve('desktop-tauri/ui'), AGENT2API_SELF_UPDATE: '0', AGENT2API_CAPTCHA_ENABLED: '0',
  AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '',
  USERPROFILE: profile }
const server = spawn(path.resolve(process.argv[2]), [], { cwd: home, env, windowsHide: true,
  stdio: ['ignore', 'pipe', 'pipe'] })
let log = '', browser
for (const stream of [server.stdout, server.stderr]) stream.on('data', chunk => { log += chunk })
const results = [], errors = []
const pause = ms => new Promise(resolve => setTimeout(resolve, ms))
async function check(name, action) {
  try { await action(); results.push({ name, passed: true }); console.log('PASS', name) }
  catch (error) { results.push({ name, passed: false, error: error.stack }); console.error('FAIL', name, error.message) }
}
try {
  let ready = false
  for (let i = 0; i < 150; i++) {
    if (server.exitCode !== null) throw new Error('Gateway exited before readiness')
    try { if ((await fetch(base + '/health')).ok) { ready = true; break } } catch {}
    await pause(200)
  }
  assert(ready)
  const session = await createFixturePanelSession(base, { username: 'fixture', password: randomUUID() + 'Aa!' })
  const response = await fetch(base + '/api/custom-providers', { method: 'POST',
    headers: { 'x-panel-token': session.accessToken, 'Content-Type': 'application/json' },
    body: JSON.stringify({ name: 'Existing fixture', protocol: 'chat_completions',
      baseUrl: `http://127.0.0.1:${upstream.address().port}/v1`,
      keyGroups: [{ id: 'main', name: 'Main', enabled: true, apiKeys: ['fixture-key'], models: ['fixture-model'] }] }) })
  assert.equal(response.status, 200)
  const value = await response.json()
  const providerId = (value.data || value).provider.id
  browser = process.env.BROWSER_CDP_URL
    ? await chromium.connectOverCDP(process.env.BROWSER_CDP_URL)
    : await chromium.launch({ headless: true, executablePath: process.env.BROWSER_EXECUTABLE })
  for (const width of [1440, 800, 390]) {
    const mobile = width === 390
    const label = `desktop ${width}px`
    const context = await browser.newContext({ locale: 'zh-CN', serviceWorkers: 'block',
      viewport: { width: 1440, height: 1000 },
      isMobile: mobile, hasTouch: mobile })
    await installFixturePanelSession(context, base, session, key)
    await isolateUpdateNotice(context)
    const page = await context.newPage()
    page.setDefaultTimeout(6000)
    page.on('pageerror', error => errors.push({ label, error: error.stack }))
    page.on('console', message => { if (message.type() === 'error') errors.push({ label, error: message.text() }) })
    const close = async () => {
      await page.evaluate(() => window.wbAddAccountModal?.close())
      await page.getByRole('dialog').waitFor({ state: 'hidden' })
    }
    const open = async () => {
      await page.getByRole('button', { name: /添加账号/ }).first().click()
      await page.locator('[data-provider="__new__"]').waitFor()
    }
    const healthy = async () => {
      assert.equal(await page.getByText('界面渲染异常，请重试或关闭后重新打开。', { exact: true }).count(), 0)
      await page.locator('#custom-name-input:visible').waitFor()
    }
    const assertNarrowFormFits = async (entry, phase) => {
      if (width !== 390) return
      await pause(250) // Measure and capture the final dialog/selection transition positions.
      const layout = await page.locator('.channel-account-dialog:visible .acct-dlg-scroll').evaluate(scroll => {
        const box = scroll.getBoundingClientRect()
        return { left: box.left, right: box.left + scroll.clientWidth, scrollLeft: scroll.scrollLeft,
          scrollWidth: scroll.scrollWidth, clientWidth: scroll.clientWidth,
          elements: [...scroll.querySelectorAll('.add-field > label,.add-field > input,.channel-protocol-tabs,.channel-editor-title > strong,[data-key-row] input,[data-key-row] button')]
            // Base UI keeps 1px aria-hidden inputs solely for native form bookkeeping.
            .filter(node => node.getClientRects().length && node.getAttribute('aria-hidden') !== 'true')
            .map(node => { const rect = node.getBoundingClientRect(); return { tag: node.tagName,
              text: node.tagName === 'INPUT' ? node.getAttribute('aria-label') || node.id : node.textContent,
              left: rect.left, right: rect.right } }) }
      })
      await writeFile(path.join(home, `layout-390-${entry.replace(':', '-')}-${phase}.json`), JSON.stringify(layout, null, 2))
      assert(layout.scrollWidth <= layout.clientWidth + 1, `${phase}: account form must not overflow horizontally`)
      assert.equal(layout.scrollLeft, 0, `${phase}: focus must not move the form horizontally`)
      for (const element of layout.elements) assert(element.left >= layout.left - 1 && element.right <= layout.right + 1,
        `${phase}: ${element.tag} ${element.text} must fit inside the form`)
      await page.screenshot({ path: path.join(home, `layout-390-${entry.replace(':', '-')}-${phase}.png`) })
    }
    await page.goto(base, { waitUntil: 'domcontentloaded' })
    const skipOnboarding = page.getByRole('button', { name: '跳过并直接进入', exact: true })
    if (await skipOnboarding.count()) await skipOnboarding.click()
    await page.locator('.nav-item[data-page="accounts"]').click()
    await page.setViewportSize({ width, height: mobile ? 844 : 1000 })
    for (const entry of ['__new__', 'preset:openai']) {
      await check(`${label} ${entry} renders credentials and grouped Keys`, async () => {
        await open()
        await page.locator(`[data-provider="${entry}"]`).click()
        await healthy()
        await page.locator('#create-channel-0-keys').waitFor()
        await assertNarrowFormFits(entry, 'initial')
        if (width === 390) {
          await page.locator('#custom-baseurl-input').focus()
          await assertNarrowFormFits(entry, 'baseurl-focus')
          await page.getByRole('radio', { name: 'Anthropic 兼容', exact: true }).click()
          assert.equal(await page.getByRole('radio', { name: 'Anthropic 兼容', exact: true }).getAttribute('aria-checked'), 'true')
          await assertNarrowFormFits(entry, 'protocol-selection')
          await page.getByRole('radio', { name: 'OpenAI 兼容', exact: true }).click()
        }
      })
      if (!results.at(-1).passed) { await close(); continue }
      await check(`${label} ${entry} Key panel closes with Escape and preserves the form`, async () => {
        await page.getByRole('button', { name: '查看分组 Key', exact: true }).first().click()
        await page.locator('[data-channel-panel="keys"]:visible').waitFor()
        await page.keyboard.press('Escape')
        await page.locator('[data-channel-panel="keys"]').waitFor({ state: 'hidden' })
        await healthy()
        assert.equal(await page.getByRole('button', { name: '查看分组 Key', exact: true }).first().evaluate(node => node === document.activeElement), true)
      })
      await check(`${label} ${entry} multiple Keys have independent names on the same row`, async () => {
        const first = page.locator('[data-key-row]').first()
        await first.getByRole('textbox', { name: '账号名称', exact: true }).fill('Personal')
        await first.locator('input[aria-label="API Key"]').fill('first-fixture-key')
        await page.getByRole('button', { name: /添加另一个密钥/ }).click()
        const second = page.locator('[data-key-row]').nth(1)
        await second.getByRole('textbox', { name: '账号名称', exact: true }).fill('Team')
        await second.locator('input[aria-label="API Key"]').fill('second-fixture-key')
        await assertNarrowFormFits(entry, 'key-focus')
        for (const row of [first, second]) {
          const name = await row.getByRole('textbox', { name: '账号名称', exact: true }).boundingBox()
          const credential = await row.locator('input[aria-label="API Key"]').boundingBox()
          assert(name && credential && Math.abs(name.y - credential.y) < 3, 'Name and Key must stay on one line')
        }
        assert.equal(await first.getByRole('textbox', { name: '账号名称', exact: true }).inputValue(), 'Personal')
        await page.screenshot({ path: path.join(home, `key-rows-${width}-${entry.replace(':', '-')}.png`) })
        await second.getByRole('button', { name: '移除账号', exact: true }).click()
      })
      await check(`${label} ${entry} explicit model fetch and confirmation remain usable`, async () => {
        await page.locator('#custom-baseurl-input').fill(`http://127.0.0.1:${upstream.address().port}/v1`)
        await page.locator('#create-channel-0-keys').fill('fixture-key')
        const group = page.locator('[data-channel-model-group="0"]:visible')
        await group.getByRole('button', { name: '获取模型', exact: true }).click()
        const panel = page.locator('[data-channel-panel="models"]:visible')
        await panel.getByText('fixture-model', { exact: true }).waitFor()
        assert.equal(await panel.evaluate(node => node.scrollWidth <= node.clientWidth + 1), true)
        assert(await panel.locator('.channel-panel-list').evaluate(node => node.clientHeight >= 32), 'Model choices must have usable scroll space')
        assert.deepEqual(await group.locator('code').allTextContents(), [])
        await panel.getByRole('checkbox').first().check()
        await page.screenshot({ path: path.join(home, `model-panel-${width}-${entry.replace(':', '-')}.png`) })
        await panel.getByRole('button', { name: '确认选择', exact: true }).click()
        await panel.waitFor({ state: 'hidden' })
        assert.deepEqual(await group.locator('code').allTextContents(), ['fixture-model'])
      })
      await check(`${label} ${entry} switching account settings closes the panel and preserves drafts`, async () => {
        await page.locator('#custom-name-input').fill('Draft fixture')
        await page.getByRole('button', { name: '查看分组 Key', exact: true }).first().click()
        await page.locator('[data-channel-panel="keys"]:visible').waitFor()
        await page.locator('.acct-dlg-nav').getByRole('button', { name: '转发行为', exact: true }).click()
        await page.locator('[data-channel-panel="keys"]').waitFor({ state: 'hidden' })
        await page.locator('.acct-dlg-nav').getByRole('button', { name: '连接与凭证', exact: true }).click()
        assert.equal(await page.locator('#custom-name-input').inputValue(), 'Draft fixture')
        await healthy()
      })
      await close()
    }
    await check(`${label} existing channel renders and opens its Key panel`, async () => {
      await open()
      await page.locator(`button[data-provider="${providerId}"]`).click()
      await page.locator(`[id="append-channel-${providerId}-0-keys"]:visible`).waitFor()
      assert.equal(await page.getByText('界面渲染异常，请重试或关闭后重新打开。', { exact: true }).count(), 0)
      await page.getByRole('button', { name: '查看分组 Key', exact: true }).first().click()
      await page.locator('[data-channel-panel="keys"]:visible').waitFor()
    })
    await check(`${label} nested channel editor keeps its own panel and Escape handling`, async () => {
      await page.keyboard.press('Escape')
      await page.getByRole('button', { name: '管理渠道 Key 分组与模型', exact: true }).click()
      const editor = page.getByRole('dialog', { name: '编辑渠道', exact: true })
      await editor.locator('#edit-channel-name').waitFor()
      await editor.getByRole('button', { name: '查看分组 Key', exact: true }).first().click()
      await editor.locator('[data-channel-panel="keys"]:visible').waitFor()
      await page.keyboard.press('Escape')
      await editor.locator('[data-channel-panel="keys"]').waitFor({ state: 'hidden' })
      assert.equal(await editor.isVisible(), true)
      await editor.getByRole('button', { name: '取消', exact: true }).click()
      await editor.waitFor({ state: 'hidden' })
      await page.locator(`[id="append-channel-${providerId}-0-keys"]:visible`).waitFor()
    })
    await page.screenshot({ path: path.join(home, `account-form-${width}.png`) })
    await close()
    await context.close()
  }
  await check('mobile app add-account sheet renders its existing credential flow', async () => {
    const context = await browser.newContext({ locale: 'zh-CN', serviceWorkers: 'block',
      viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true })
    await installFixturePanelSession(context, base, session, key)
    const page = await context.newPage()
    page.setDefaultTimeout(6000)
    page.on('pageerror', error => errors.push({ label: 'mobile app', error: error.stack }))
    await page.goto(base + '/m', { waitUntil: 'domcontentloaded' })
    await page.locator('nav[aria-label="主导航"]').getByRole('button', { name: '账号', exact: true }).click()
    await page.getByRole('button', { name: '添加', exact: true }).click()
    await page.getByPlaceholder('备注名称（选填）').waitFor()
    await page.getByRole('button', { name: '选择提供商', exact: true }).click()
    await page.getByPlaceholder('搜索提供商名称或标识').waitFor()
    await page.locator('.fc-sheet-panel').last().getByRole('button', { name: '关闭', exact: true }).last().click()
    await page.getByPlaceholder('搜索提供商名称或标识').waitFor({ state: 'hidden' })
    await page.getByPlaceholder('备注名称（选填）').fill('Mobile draft')
    assert.equal(await page.getByText('界面渲染异常，请重试或关闭后重新打开。', { exact: true }).count(), 0)
    await page.screenshot({ path: path.join(home, 'mobile-account-sheet.png') })
    await context.close()
  })
} finally {
  await browser?.close()
  server.kill()
  await new Promise(resolve => upstream.close(resolve))
  await writeFile(path.join(home, 'server.log'), log)
  await writeFile(path.join(home, 'results.json'), JSON.stringify({ results, errors }, null, 2))
  console.log('Evidence:', home)
}
if (results.some(result => !result.passed) || errors.length) process.exitCode = 1
