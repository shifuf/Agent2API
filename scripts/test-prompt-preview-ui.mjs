import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'

const fromIslands = createRequire(new URL('../desktop-tauri/ui-islands/package.json', import.meta.url))
const { build } = fromIslands('esbuild')
const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright')

test('prompt preview sends only the explicitly selected sample and hides outdated matches', async () => {
  const { outputFiles } = await build({
    stdin: { resolveDir: fileURLToPath(new URL('../desktop-tauri/ui-islands/', import.meta.url)), loader: 'tsx', contents: `
      import React from 'react'
      import { createRoot } from 'react-dom/client'
      import { PromptRuleTester } from '../ui-shared/settings-prompt-tester'
      const view = { providers: [{ id: 'workbuddy', label: 'WorkBuddy' }], clients: [], models: ['model-a'] }
      const config = { rules: [], fallback: { mode: 'append', file: '', text: '' } }
      window.samples = []
      const api = { preview: ({ sample }) => {
        window.samples.push(sample)
        return new Promise(resolve => { window.finish = () => resolve({ ruleId: null, mode: 'append' }) })
      } }
      createRoot(document.body).render(<PromptRuleTester api={api} config={config} view={view} t={text => text} />)
    ` },
    alias: { '@ui': fileURLToPath(new URL('../desktop-tauri/ui-kit/src', import.meta.url)),
      react: fromIslands.resolve('react/package.json').replace(/package\.json$/, ''),
      'react-dom': fromIslands.resolve('react-dom/package.json').replace(/package\.json$/, '') },
    bundle: true, write: false, jsx: 'automatic', define: { 'process.env.NODE_ENV': '"production"' },
  })
  const browser = await chromium.launch({ executablePath: process.env.BROWSER_EXECUTABLE, headless: true })
  try {
    const page = await browser.newPage()
    await page.clock.install()
    await page.addScriptTag({ content: outputFiles[0].text })
    const model = page.getByLabel('模型')
    await model.waitFor()
    await page.clock.runFor(1000)
    assert.deepEqual(await page.evaluate(() => window.samples), [])
    await model.fill('model-b')
    await page.clock.runFor(1000)
    assert.deepEqual(await page.evaluate(() => window.samples), [])
    const preview = page.getByRole('button', { name: '预览', exact: true })
    await preview.click()
    assert.deepEqual(await page.evaluate(() => window.samples), [{ provider: 'workbuddy', client: 'other', model: 'model-b' }])
    assert.equal(await preview.isDisabled(), true)
    await model.fill('model-c')
    await page.evaluate(() => window.finish())
    await page.clock.runFor(1000)
    const match = page.getByText('兜底 · 未命中任何规则')
    assert.equal(await match.count(), 0)
    await preview.click()
    await page.evaluate(() => window.finish())
    await match.waitFor()
  } finally {
    await browser.close()
  }
})
