// Run with a freshly built headless binary; credentials and data are local fixtures.
// node scripts/test-key-row-metadata.mjs <path-to-agent2api-server>
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { access, mkdtemp, rm } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const executable = path.resolve(process.argv[2] || '')
assert.ok(process.argv[2], 'Pass the built agent2api-server binary path')
await access(executable)
const temp = await mkdtemp(path.join(os.tmpdir(), 'agent2api-key-rows-'))
const adminKey = 'local-key-row-admin'
const secrets = ['row-credential-first-123456789', 'row-credential-second-987654321', 'row-credential-third-567894321']
const reserve = http.createServer()
reserve.listen(0, '127.0.0.1')
await once(reserve, 'listening')
const port = reserve.address().port
await new Promise(resolve => reserve.close(resolve))
const base = `http://127.0.0.1:${port}`
let child, childExit, logs = ''

async function request(endpoint, body, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(base + endpoint, { method, headers: {
    Authorization: `Bearer ${adminKey}`, 'Content-Type': 'application/json',
  }, ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(15000) })
  const json = await response.json()
  return { status: response.status, body: json.success === true && Object.hasOwn(json, 'data') ? json.data : json }
}
async function ok(endpoint, body, method) {
  const result = await request(endpoint, body, method)
  assert.equal(result.status, 200, `${endpoint} must accept valid key-row metadata`)
  return result.body
}
function noSecrets(value) {
  const text = JSON.stringify(value)
  for (const key of secrets) assert.equal(text.includes(key), false, 'Management responses must not include complete upstream credentials')
  assert.equal(text.includes('"apiKey"'), false, 'Public rows must omit the upstream credential field')
  assert.equal(text.includes('"keyEntries"'), false, 'Credential input must not be reflected into management responses')
}
async function start() {
  child = spawn(executable, [], { windowsHide: true, cwd: temp, env: {
    ...process.env, AGENT2API_PROXY_HOME: temp, AGENT2API_HOST: '127.0.0.1', AGENT2API_PROXY_PORT: String(port),
    AGENT2API_PROXY_API_KEY: adminKey, AGENT2API_ACCOUNT_KEY: '2'.repeat(64), AGENT2API_SELF_UPDATE: '0',
    AGENT2API_PANEL_PORT: '', AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '',
  }, stdio: ['ignore', 'pipe', 'pipe'] })
  child.stdout.on('data', chunk => { logs = (logs + chunk).slice(-20000) })
  child.stderr.on('data', chunk => { logs = (logs + chunk).slice(-20000) })
  childExit = once(child, 'exit')
  for (let attempt = 0; attempt < 100; attempt++) {
    if (child.exitCode !== null) throw new Error(`Local gateway exited with ${child.exitCode}`)
    try { await ok('/api/custom-providers'); return } catch {}
    await delay(300)
  }
  throw new Error('Local gateway did not become ready')
}
async function stop() {
  if (!child) return
  if (child.exitCode === null) child.kill()
  await childExit
  child = undefined
}
async function provider(id) {
  const result = await ok('/api/custom-providers')
  noSecrets(result)
  return result.providers.find(row => row.id === id)
}

try {
  await start()
  const created = await ok('/api/custom-providers', { name: 'Local named Key channel', protocol: 'chat_completions',
    baseUrl: 'http://127.0.0.1:1/v1', keyGroups: [{ id: 'g', name: 'Group', models: ['wire-model'], keyEntries: [
      { apiKey: ` ${secrets[0]} `, name: ' First row ', enabled: false },
      { apiKey: secrets[1], name: 'Second row', enabled: true },
      { apiKey: '   ', name: 'Empty row', enabled: false },
    ] }] })
  noSecrets(created)
  assert.equal(created.accounts.length, 2, 'A blank draft must not create an account')
  const id = created.provider.id
  let group = (await provider(id)).keyGroups[0]
  assert.deepEqual(group.keys.map(({ name, enabled }) => ({ name, enabled })), [
    { name: 'First row', enabled: false }, { name: 'Second row', enabled: true },
  ])
  const originalIds = [...group.accountIds]
  // Old apiKeys clients can still append without resetting retained account settings.
  await ok('/api/custom-providers/update', { id, keyGroups: [{ id: 'g', name: 'Group', models: ['wire-model'],
    accountIds: originalIds, apiKeys: [secrets[2]] }] })
  group = (await provider(id)).keyGroups[0]
  assert.equal(group.keys.length, 3)
  assert.deepEqual(group.keys.slice(0, 2).map(({ name, enabled }) => ({ name, enabled })), [
    { name: 'First row', enabled: false }, { name: 'Second row', enabled: true },
  ])
  await ok('/api/custom-providers/update', { id, keyGroups: [{ id: 'g', name: 'Group', models: ['wire-model'],
    accountIds: group.accountIds, keys: [{ accountId: originalIds[0], name: 'Renamed first', enabled: true },
      { accountId: originalIds[1], enabled: false }] }] })
  group = (await provider(id)).keyGroups[0]
  assert.deepEqual(group.keys.slice(0, 2).map(({ name, enabled }) => ({ name, enabled })), [
    { name: 'Renamed first', enabled: true }, { name: 'Second row', enabled: false },
  ])
  const before = await provider(id)
  for (const invalid of [
    { apiKeys: ['conflicting-local-key'], keyEntries: [{ apiKey: 'other-local-key', name: 'Mismatch' }] },
    { keyEntries: [{ apiKey: 'duplicate-local-key', name: 'One' }, { apiKey: ' duplicate-local-key ', name: 'Two' }] },
    { keyEntries: [{ apiKey: 'new-local-key', name: '字'.repeat(101) }] },
    { keyEntries: [{ apiKey: 'new-local-key', enabled: 'false' }] },
    { keys: [{ accountId: 'not-retained', name: 'Forbidden edit' }] },
  ]) {
    const result = await request('/api/custom-providers/update', { id, name: 'Must not replace provider name',
      keyGroups: [{ id: 'g', models: ['wire-model'], accountIds: group.accountIds, ...invalid }] })
    assert.equal(result.status, 400, 'Malformed or ambiguous per-key metadata must be rejected')
    assert.deepEqual(await provider(id), before, 'Rejected requests must preserve the full channel and account metadata')
  }
  // Duplicate existing credential + retained ID is rejected before any deletion or update.
  const duplicateExisting = await request('/api/custom-providers/update', { id, name: 'Must roll back', keyGroups: [
    { id: 'g', models: ['wire-model'], accountIds: group.accountIds,
      keyEntries: [{ apiKey: secrets[0], name: 'Must not apply', enabled: false }] },
  ] })
  assert.equal(duplicateExisting.status, 400)
  assert.deepEqual(await provider(id), before)
  await stop()
  await start()
  assert.deepEqual(await provider(id), before, 'Row names and enabled state must survive a gateway restart')
  console.log('PASS: HTTP per-Key names/enabled, blank rows, legacy append preservation, explicit existing edits, duplicate/type/length validation, rejected-write preservation, secret-free projection and restart persistence')
} catch (error) {
  console.error(logs)
  throw error
} finally {
  await stop()
  assert.ok(path.resolve(temp).startsWith(path.resolve(os.tmpdir()) + path.sep))
  await rm(temp, { recursive: true, force: true })
}
