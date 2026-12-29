import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import vm from 'node:vm'

const source = await readFile(new URL('../desktop-tauri/src-tauri/server/src/web_shim.rs', import.meta.url), 'utf8')
const appSource = await readFile(new URL('../desktop-tauri/ui/app.js', import.meta.url), 'utf8')
const start = source.indexOf('  function emitNetworkStatus(')
const end = source.indexOf('\n  function call(', start)
assert.ok(start >= 0 && end > start)
const context = vm.createContext({
  Error, URL, currentFlow: null, managementGeneration: 1, apiKey: '', desktop: null,
  window: { location: { href: 'https://panel.example.test/' } },
  ensureFreshSession: async () => {}, storedPanelToken: () => '', asError: value => new Error(String(value)),
  emitNetworkStatus: () => {}, clearPanelAuth: () => {},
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
await assert.rejects(context.httpCall('GET', '/api/logs', null), /网关服务暂不可用（HTTP 502）/)
console.log('PASS: empty/HTML 524 is identified as an intermediary timeout and empty 502 retains its HTTP status')

const keyStart = source.indexOf('  function storeKey(')
const keyEnd = source.indexOf('\n  // ── 面板双令牌', keyStart)
const logoutStart = source.indexOf('    panelLogout: async function () {')
const logoutEnd = source.indexOf('\n    },', logoutStart)
assert.ok(keyStart >= 0 && keyEnd > keyStart && logoutStart >= 0 && logoutEnd > logoutStart)
const stored = new Map([['agent2api.webKey', 'fixture-management-key']])
const calls = []
let tokensCleared = false
const logoutContext = vm.createContext({
  apiKey: 'fixture-management-key',
  KEY_STORAGE: 'agent2api.webKey',
  localStorage: {
    setItem: (name, value) => stored.set(name, value),
    removeItem: name => stored.delete(name),
  },
  notifyManagementSessionChanged: () => {},
  clearPanelAuth: () => { tokensCleared = true },
  call: async (method, path) => { calls.push([method, path]); throw new Error('fixture logout failed') },
})
vm.runInContext(source.slice(keyStart, keyEnd), logoutContext)
vm.runInContext('var panel = ({' + source.slice(logoutStart, logoutEnd) + '\n    }});', logoutContext)
await assert.rejects(logoutContext.panel.panelLogout(), /fixture logout failed/)
assert.equal(stored.get('agent2api.webKey'), 'fixture-management-key')
assert.equal(logoutContext.apiKey, 'fixture-management-key')
assert.equal(tokensCleared, false)
logoutContext.call = async (method, path) => { calls.push([method, path]) }
await logoutContext.panel.panelLogout()
assert.deepEqual(calls, [['POST', '/api/panel/logout'], ['POST', '/api/panel/logout']])
assert.equal(stored.has('agent2api.webKey'), false)
assert.equal(logoutContext.apiKey, '')
assert.equal(tokensCleared, true)
console.log('PASS: successful explicit logout clears browser management Key and tokens; failed logout preserves credentials')

const authStart = source.indexOf('  var panelExpiresAt = 0;')
const authEnd = source.indexOf("  window.addEventListener('storage'", authStart)
assert.ok(authStart >= 0 && authEnd > authStart)
const panelAuth = new Map()
const clearedNotifications = []
const authContext = vm.createContext({
  Date, PANEL_AUTH: 'fixture-panel-auth',
  localStorage: {
    getItem: name => panelAuth.get(name) ?? null,
    setItem: (name, value) => panelAuth.set(name, value),
    removeItem: name => panelAuth.delete(name),
  },
  notifyManagementSessionChanged: () => {
    clearedNotifications.push({ stored: panelAuth.has('fixture-panel-auth'), expiry: authContext.currentExpiry() })
  },
})
vm.runInContext(source.slice(authStart, authEnd), authContext)
authContext.clearPanelAuth()
assert.equal(clearedNotifications.length, 0, 'clearing absent panel credentials must not trigger authenticated background refreshes')
panelAuth.set('fixture-panel-auth', JSON.stringify({ access: 'fixture-access', refresh: 'fixture-refresh', expiresAt: 12345 }))
authContext.clearPanelAuth()
assert.deepEqual(clearedNotifications, [{ stored: false, expiry: 0 }], 'session change listeners observe credentials after removal')
authContext.clearPanelAuth()
assert.equal(clearedNotifications.length, 1, 'repeated unauthorized responses must not notify and restart each other')
authContext.rememberExpiry(7200)
assert.ok(authContext.currentExpiry() > Date.now())
authContext.clearPanelAuth()
assert.deepEqual(clearedNotifications[1], { stored: false, expiry: 0 })
authContext.clearPanelAuth()
assert.equal(clearedNotifications.length, 2)
console.log('PASS: clearing panel authentication is idempotent and listeners observe cleared state')

const snapshotStart = appSource.indexOf('function renderModels()')
const snapshotEnd = appSource.indexOf('\n// 在途请求可能早于插件操作', snapshotStart)
assert.ok(snapshotStart >= 0 && snapshotEnd > snapshotStart)
let modelRenderCount = 0
let modelLoadCount = 0
const snapshotContext = vm.createContext({
  state: null,
  stateError: '',
  lastSessionRev: '',
  currentPage: 'gateway',
  persistedProviderIcons: null,
  window: {
    wbAccountsView: { refreshCaches: () => {}, render: () => {} },
    wbModelsPanel: {
      render: () => { modelRenderCount += 1 },
      load: () => { modelLoadCount += 1 },
    },
  },
  applyAccounts: next => { snapshotContext.state = { ...snapshotContext.state, accounts: next } },
  renderGateway: () => {},
  renderProxyStatus: () => {},
  renderTopbarStatus: () => {},
  renderAccountsView: () => {},
  publishRefreshStatus: () => {},
  markInitialLoadSettled: () => {},
})
vm.runInContext(appSource.slice(snapshotStart, snapshotEnd), snapshotContext)
assert.equal(snapshotContext.applySessionSnapshot({
  rev: 'fixture-session-revision',
  accounts: { accounts: [{ id: 'fixture-account' }] },
}), true)
assert.equal(modelRenderCount, 1, 'a session snapshot should redraw the models island through its public bridge')
assert.equal(modelLoadCount, 1, 'a gateway session snapshot should refresh the model catalog')
console.log('PASS: applying a management session snapshot redraws and refreshes the models island through its bridge')
