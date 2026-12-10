import assert from 'node:assert/strict'
import test from 'node:test'
import { createKeyRow, pasteKeyRows, keyGroupPayload, keyModelTargets, applyKeyModelSelections } from './channel-key-rows.ts'

test('multiple pasted Keys preserve the original name and keep other row identities', () => {
  const first = { ...createKeyRow(), name: 'Personal', enabled: false }
  const last = { ...createKeyRow(), apiKey: 'key-last', name: 'Team' }
  const rows = pasteKeyRows([first, last], first.id, 'key-a\nkey-b,key-a')
  assert.equal(rows.length, 3)
  assert.deepEqual(rows.map(row => row.apiKey), ['key-a', 'key-b', 'key-last'])
  assert.equal(rows[0].id, first.id)
  assert.equal(rows[0].name, 'Personal')
  assert.equal(rows[0].enabled, false)
  assert.equal(rows[2].id, last.id)
  assert.equal(new Set(rows.map(row => row.id)).size, 3)
})

test('submission follows row identity after reorder and skips only blank credentials', () => {
  const personal = { ...createKeyRow(), apiKey: ' key-a ', name: ' Personal ', enabled: false }
  const team = { ...createKeyRow(), apiKey: 'key-b', name: 'Team' }
  const body = keyGroupPayload({ id: 'g', name: 'g', enabled: true, accountIds: ['saved'], models: ['MODEL'],
    apiKeys: ['stale'], keyEntries: [team, createKeyRow(), personal], keys: [{ accountId: 'saved', name: 'Renamed', enabled: false, tail: 'abcd' }] })
  assert.equal(Object.hasOwn(body, 'apiKeys'), false)
  assert.deepEqual(body.keyEntries, [{ apiKey: 'key-b', name: 'Team', enabled: true }, { apiKey: 'key-a', name: 'Personal', enabled: false }])
  assert.deepEqual(body.keys, [{ accountId: 'saved', name: 'Renamed', enabled: false }])
  assert.deepEqual(body.models, ['MODEL'])
})

test('legacy Key drafts keep credentials and safe saved-account metadata', () => {
  const body = keyGroupPayload({ id: 'g', apiKeys: ['key-a'], accountIds: ['a'], keys: [{ accountId: 'a', tail: 'abcd' }] })
  assert.deepEqual(body.keyEntries, [{ apiKey: 'key-a', name: '', enabled: true }])
  assert.deepEqual(body.keys, [{ accountId: 'a' }])
})

test('each Key submits its own model selection, including an explicit empty selection', () => {
  const draft = { ...createKeyRow(), apiKey: 'new-key', models: ['gpt'] }
  const body = keyGroupPayload({ id: 'group', models: ['gpt', 'claude'], accountIds: ['saved'],
    keyEntries: [draft], keys: [{ accountId: 'saved', models: [] }] })
  assert.deepEqual(body.keyEntries[0].models, ['gpt'])
  assert.deepEqual(body.keys[0].models, [])
})

test('model discovery and confirmation address individual Keys inside the same group', () => {
  const blank = createKeyRow()
  const fresh = { ...createKeyRow(), apiKey: 'new-key', name: 'GPT' }
  const group = { id: 'group', models: ['legacy'], accountIds: ['saved'],
    keys: [{ accountId: 'saved', name: 'Claude', models: ['claude'] }], keyEntries: [blank, fresh] }
  const targets = keyModelTargets(group)
  assert.deepEqual(targets.map(target => [target.choice, target.name, target.models]), [
    ['saved:saved', 'Claude', ['claude']], ['new:0', 'GPT', ['legacy']]])
  assert.deepEqual(targets.map(target => target.inherited), [false, true])
  const edited = applyKeyModelSelections(group, { [targets[1].id]: ['gpt'] })
  assert.deepEqual(edited.keys, group.keys)
  assert.deepEqual(edited.keyEntries[1].models, ['gpt'])
  assert.equal(edited.keyEntries[0].models, undefined)
  assert.deepEqual(edited.models, ['legacy'])
  assert.deepEqual(group.keyEntries[1].models, undefined)
})
