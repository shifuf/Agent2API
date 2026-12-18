// Run with a headless binary. The gateway data and upstream are isolated locally.
import assert from 'node:assert/strict'
import { spawn } from 'node:child_process'
import { once } from 'node:events'
import { access, mkdtemp, rm } from 'node:fs/promises'
import http from 'node:http'
import os from 'node:os'
import path from 'node:path'
import { setTimeout as delay } from 'node:timers/promises'

const executable = path.resolve(process.argv[2])
await access(executable)
const directory = await mkdtemp(path.join(os.tmpdir(), 'agent2api-model-account-sync-'))
const adminKey = 'model-account-sync-local-admin'
let upstreamModels = ['old-model', 'NEW-model']
let upstreamStatus = 200
let releaseFetch
let fetchStarted
const upstream = http.createServer(async (request, response) => {
  const key = String(request.headers.authorization || '').replace(/^Bearer /, '')
  if (request.method === 'GET') {
    fetchStarted?.()
    if (releaseFetch) await releaseFetch
    response.writeHead(upstreamStatus, { 'Content-Type': 'application/json' })
    response.end(JSON.stringify(upstreamStatus === 200
      ? { data: upstreamModels.map(id => ({ id, object: 'model' })) }
      : { error: { message: 'temporary upstream failure' } }))
    return
  }
  const chunks = []
  for await (const chunk of request) chunks.push(chunk)
  const body = JSON.parse(Buffer.concat(chunks).toString())
  if (body.stream) {
    response.writeHead(200, { 'Content-Type': 'text/event-stream' })
    response.end(`data: ${JSON.stringify({ id: 'sync-chat', object: 'chat.completion.chunk', model: body.model,
      choices: [{ index: 0, delta: { role: 'assistant', content: `${key}/${body.model}` }, finish_reason: null }] })}\n\n`
      + `data: ${JSON.stringify({ id: 'sync-chat', object: 'chat.completion.chunk', model: body.model,
        choices: [{ index: 0, delta: {}, finish_reason: 'stop' }],
        usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } })}\n\ndata: [DONE]\n\n`)
    return
  }
  response.writeHead(200, { 'Content-Type': 'application/json' })
  response.end(JSON.stringify({ id: 'sync-chat', object: 'chat.completion', model: body.model,
    choices: [{ index: 0, message: { role: 'assistant', content: `${key}/${body.model}` }, finish_reason: 'stop' }],
    usage: { prompt_tokens: 1, completion_tokens: 1, total_tokens: 2 } }))
})
upstream.listen(0, '127.0.0.1')
await once(upstream, 'listening')
const upstreamUrl = `http://127.0.0.1:${upstream.address().port}/v1`
const reservation = http.createServer()
reservation.listen(0, '127.0.0.1')
await once(reservation, 'listening')
const port = reservation.address().port
await new Promise(resolve => reservation.close(resolve))
const base = `http://127.0.0.1:${port}`
let gateway
let gatewayExit
let output = ''

async function request(endpoint, body, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch(base + endpoint, { method,
    headers: { Authorization: `Bearer ${adminKey}`, 'Content-Type': 'application/json' },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }), signal: AbortSignal.timeout(20000) })
  const value = await response.json()
  return { status: response.status, body: value.success === true && Object.hasOwn(value, 'data') ? value.data : value }
}

async function ok(...arguments_) {
  const result = await request(...arguments_)
  assert.equal(result.status, 200, `${arguments_[0]} ${JSON.stringify(result.body)}`)
  return result.body
}

async function startGateway() {
  gateway = spawn(executable, [], { windowsHide: true, cwd: directory,
    env: { ...process.env, AGENT2API_PROXY_HOME: directory, WORKBUDDY_PROXY_HOME: directory,
      AGENT2API_PROXY_PORT: String(port), AGENT2API_HOST: '127.0.0.1', AGENT2API_SELF_UPDATE: '0',
      AGENT2API_PROXY_API_KEY: adminKey, AGENT2API_ACCOUNT_KEY: '6'.repeat(64),
      AGENT2API_ADMIN_USER: '', AGENT2API_ADMIN_PASSWORD: '', AGENT2API_ADMIN_PASSWORD_HASH: '' },
    stdio: ['ignore', 'pipe', 'pipe'] })
  gateway.stdout.on('data', chunk => { output = (output + chunk).slice(-20000) })
  gateway.stderr.on('data', chunk => { output = (output + chunk).slice(-20000) })
  gatewayExit = once(gateway, 'exit')
  for (let attempt = 0; attempt < 120; attempt++) {
    assert.equal(gateway.exitCode, null, 'Gateway exited before readiness')
    try { await ok('/health'); return } catch {}
    await delay(250)
  }
  throw new Error('Gateway readiness timeout')
}

async function stopGateway() {
  if (gateway && gateway.exitCode === null) gateway.kill()
  if (gatewayExit) await gatewayExit
}


async function save(group) {
  const current = await ok('/api/routing/groups')
  return ok('/api/routing/groups', { id: group.id, group,
    revision: current.groups.find(row => row.group.id === group.id)?.revision || current.newRevision }, 'PUT')
}
async function preview(model) { return (await ok('/api/routing/preview', { model })).queue }
async function reply(model) {
  const result = await ok('/v1/chat/completions', { model, messages: [{ role: 'user', content: 'ping' }] })
  return result.choices[0].message.content
}
try {
  await startGateway()
  const a = await ok('/api/custom-providers', { name: 'Apikeyruo', baseUrl: upstreamUrl, protocol: 'chat_completions',
    keyGroups: [{ id: 'a', apiKeys: ['key-a-one', 'key-a-two'], models: ['gpt-6.1-sol','gpt-6.3-astra'], enabled: true }] })
  const b = await ok('/api/custom-providers', { name: 'Other source', baseUrl: upstreamUrl, protocol: 'chat_completions',
    keyGroups: [{ id: 'b', apiKeys: ['key-b-one'], models: ['gpt-6.1-sol'], enabled: true }] })
  const [first, second] = a.accounts.map(account => account.id)
  const members = [{ id:'a', provider:a.provider.id, model:'gpt-6.1-sol', included:true, accounts:[first,second], accountScope:'selected' },
    { id:'b', provider:b.provider.id, model:'gpt-6.1-sol', included:true, accounts:[b.accounts[0].id], accountScope:'selected' }]
  let primary = { id:'primary', name:'Primary route', model:'public-primary', strategy:'order', sticky:'off', members }
  const other = { ...primary, id:'other', name:'Other route', model:'public-other', members:[members[0]] }
  await save(primary); await save(other)
  assert.equal((await preview(primary.model)).ordered[0].id, first)
  primary = { ...primary, members: primary.members.map(member => member.id==='a' ? {...member,frozen:true} : member) }
  await save(primary)
  assert.deepEqual((await preview(primary.model)).ordered.map(row => row.id), [b.accounts[0].id])
  assert.ok((await preview(primary.model)).blocked.some(row => row.reason.includes('手动冻结')))
  assert.ok((await reply(primary.model)).startsWith('key-b-one/'))
  assert.ok((await reply(other.model)).startsWith('key-a-one/'))
  let health=await ok('/api/routing/health')
  assert.equal(health.entries.filter(entry=>entry.manual).length,1)
  assert.equal(health.entries[0].upstreamModel,'gpt-6.1-sol')
  const oldIdentity=health.entries[0].id
  await stopGateway(); await startGateway()
  health=await ok('/api/routing/health')
  assert.equal(health.entries[0].id,oldIdentity)
  assert.deepEqual((await preview(primary.model)).ordered.map(row => row.id),[b.accounts[0].id])
  await save({...primary,name:'Updated route'})
  assert.equal((await request('/api/routing/health/recover',{id:oldIdentity,model:primary.model})).status,404)
  health=await ok('/api/routing/health')
  await ok('/api/routing/health/recover',{id:health.entries[0].id,model:primary.model})
  assert.equal((await preview(primary.model)).ordered[0].id,first)
  primary = { ...primary, members: primary.members.map(member=>member.id==='a'?{...member,frozen:false,accounts:[second]}:member) }
  await save(primary)
  assert.equal((await preview(primary.model)).ordered[0].id,second)
  assert.equal((await preview(other.model)).ordered[0].id,first)
  const accounts=(await ok('/api/accounts')).accounts
  assert.equal(accounts.find(account=>account.id===first).enabled,true)
  assert.equal(accounts.find(account=>account.id===first).hasCredentials,true)
  primary={...primary,members:primary.members.map(member=>member.id==='a'?{...member,accounts:[]}:member)}
  await save(primary)
  assert.deepEqual((await preview(primary.model)).ordered.map(row=>row.id),[b.accounts[0].id])
  primary={...primary,members:primary.members.map(member=>member.id==='a'?{...member,included:false}:member)}
  await save(primary)
  const catalog=(await ok('/api/routing/groups')).catalog
  assert.ok(catalog.some(choice=>choice.provider===a.provider.id&&choice.model==='gpt-6.1-sol'))
  primary={...primary,members:primary.members.map(member=>member.id==='a'?{...member,included:true,accounts:[second]}:member)}
  await save(primary)
  assert.equal((await preview(primary.model)).ordered[0].id,second)
  await stopGateway(); await startGateway()
  assert.equal((await preview(primary.model)).ordered[0].id,second)
  assert.equal((await preview(other.model)).ordered[0].id,first)
  console.log('PASS manual model freeze, restart persistence, stale recovery protection, other route isolation, account removal without disabling, empty selection, preserved catalog and rejoining')
} catch(error) {
  console.error(output)
  throw error
} finally {
  await stopGateway()
  upstream.closeAllConnections()
  await new Promise(resolve=>upstream.close(resolve))
  assert.equal(path.dirname(directory),os.tmpdir())
  await rm(directory,{recursive:true,force:true})
}
