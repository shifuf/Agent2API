import assert from 'node:assert/strict'
import test from 'node:test'
import { accountCanRouteModel } from './account-model-scope.ts'

test('route editor excludes incompatible Keys even when group defaults include the model', () => {
  const claude = { keyGroup: { enabled: true, models: ['gpt', 'claude'], keyModels: ['claude'] } }
  const gpt = { keyGroup: { enabled: true, models: ['gpt', 'claude'], keyModels: ['gpt'] } }
  assert.equal(accountCanRouteModel(claude, 'gpt'), false)
  assert.equal(accountCanRouteModel(claude, 'CLAUDE'), true)
  assert.equal(accountCanRouteModel(gpt, 'gpt'), true)
  assert.equal(accountCanRouteModel(gpt, 'claude'), false)
})

test('explicit empty or malformed Key selections cannot fall back to group defaults', () => {
  for (const keyModels of [[], null, 'gpt', [null, 42]]) {
    assert.equal(accountCanRouteModel({ keyGroup: { enabled: true, models: ['gpt'], keyModels } }, 'gpt'), false)
  }
})

test('legacy scopes, disabled Keys and missing credentials follow gateway eligibility', () => {
  assert.equal(accountCanRouteModel({}, 'gpt'), true)
  const legacy = { keyGroup: { enabled: true, models: ['gpt'] } }
  assert.equal(accountCanRouteModel(legacy, ' GPT '), true)
  assert.equal(accountCanRouteModel({ ...legacy, enabled: false }, 'gpt'), false)
  assert.equal(accountCanRouteModel({ ...legacy, hasCredentials: false }, 'gpt'), false)
  assert.equal(accountCanRouteModel({ keyGroup: { models: ['gpt'] } }, 'gpt'), false)
})
