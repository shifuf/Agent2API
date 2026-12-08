import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createRequire } from 'node:module'
import { readFile } from 'node:fs/promises'
import http from 'node:http'

const require = createRequire(new URL('../../package.json', import.meta.url))
const ts = require('typescript')
const source = await readFile(new URL('./request-plugin-api.ts', import.meta.url), 'utf8').catch(() => '')
const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText
const module = { exports: {} }
new Function('exports', 'module', compiled)(module.exports, module)

test('gateway extension saves only explicitly selected compatible accounts with the loaded revision', async () => {
  assert.equal(typeof module.exports.saveRequestPlugin, 'function', 'request extension API is available')
  const bodies = []
  const fixture = http.createServer(async (request, response) => {
    assert.equal(request.method, 'PUT')
    assert.equal(request.url, '/api/request-plugins/xingchi-session-handoff')
    let body = ''; for await (const chunk of request) body += chunk
    bodies.push(JSON.parse(body))
    response.setHeader('Content-Type', 'application/json')
    response.end(JSON.stringify({ config: bodies.at(-1).config, revision: 'saved', accounts: [], plugin: { id: 'xingchi-session-handoff' } }))
  })
  await new Promise(resolve => fixture.listen(0, '127.0.0.1', resolve))
  try {
    const request = async (method, path, body, options) => {
      assert.deepEqual(options, { retry: 'never' })
      return (await fetch(`http://127.0.0.1:${fixture.address().port}${path}`, {
        method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body),
      })).json()
    }
    const result = await module.exports.saveRequestPlugin(request, {
      enabled: true, accountIds: ['existing-b'], headerName: 'session_id', maxAttempts: 1,
    }, 'loaded-revision')
    assert.equal(result.revision, 'saved')
    assert.deepEqual(bodies, [{ config: {
      enabled: true, accountIds: ['existing-b'], headerName: 'session_id', maxAttempts: 1,
    }, revision: 'loaded-revision' }])
  } finally { await new Promise(resolve => fixture.close(resolve)) }
})

test('gateway extension rejects an enabled empty selection before changing server configuration', async () => {
  assert.equal(typeof module.exports.saveRequestPlugin, 'function', 'request extension API is available')
  let called = false
  await assert.rejects(module.exports.saveRequestPlugin(async () => { called = true }, {
    enabled: true, accountIds: [], headerName: 'session_id', maxAttempts: 1,
  }, 'loaded'), /账号/)
  assert.equal(called, false)
})
