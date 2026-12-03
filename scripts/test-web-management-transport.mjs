import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import vm from 'node:vm'

const source = await readFile(new URL('../desktop-tauri/src-tauri/server/src/web_shim.rs', import.meta.url), 'utf8')
const start = source.indexOf('  async function httpCall(')
const end = source.indexOf('\n  function call(', start)
assert.ok(start >= 0 && end > start)
const context = vm.createContext({
  Error, URL, currentFlow: null, managementGeneration: 1, apiKey: '',
  window: { location: { href: 'https://panel.example.test/' } },
  ensureFreshSession: async () => {}, storedPanelToken: () => '', asError: value => new Error(String(value)),
})
vm.runInContext(source.slice(start, end), context)
for (const text of ['', '<html><title>524 A timeout occurred</title></html>']) {
  context.fetch = async () => ({ status: 524, text: async () => text })
  await assert.rejects(context.httpCall('POST', '/api/custom-providers/fetch-models', {}), error => {
    assert.match(error.message, /HTTP 524/)
    assert.match(error.message, /中转.*超时|超时.*中转/)
    assert.match(error.message, /\/api\/custom-providers\/fetch-models/)
    assert.ok(!error.message.includes('本地代理返回了空响应'))
    assert.ok(!error.message.includes('<html>'))
    return true
  })
}
context.fetch = async () => ({ status: 502, text: async () => '' })
await assert.rejects(context.httpCall('GET', '/api/logs', null), /网关或中转返回了空响应.*HTTP 502.*\/api\/logs/)
console.log('PASS: empty/HTML 524 identifies intermediary timeout and management path; empty 502 retains status')
