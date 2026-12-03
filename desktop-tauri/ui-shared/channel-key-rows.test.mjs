import assert from 'node:assert/strict'
import test from 'node:test'
import { createKeyRow, pasteKeyRows, keyGroupPayload } from './channel-key-rows.ts'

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
