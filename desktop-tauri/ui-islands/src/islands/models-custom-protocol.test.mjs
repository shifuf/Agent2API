import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createRequire } from 'node:module'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import path from 'node:path'
import vm from 'node:vm'

const ts = createRequire(new URL('../../package.json', import.meta.url))('typescript')

test('editing upstream capabilities retains explicit protocols on every model in the transaction', async () => {
  const writes = []
  let provider = { id: 'custom-protocol-fixture', name: 'Fixture', protocol: 'chat_completions', models: [
    { id: 'reasoner', protocol: 'responses', enabled: true, capabilities: { supportsImages: true } },
    { id: 'vectors', protocol: 'embeddings', enabled: false },
  ], mappings: [] }
  const window = { wbProviders: {
    customList: () => [provider],
    async customRequest(method, endpoint, body) {
      assert.equal(method, 'POST')
      assert.equal(endpoint, '/api/custom-providers/models')
      writes.push(body)
      return { provider: { ...provider, models: body.models, mappings: body.mappings } }
    },
    absorbCustom: next => { provider = next },
  } }
  const context = vm.createContext({ window, console })
  const modules = new Map()
  function load(filename) {
    if (modules.has(filename)) return modules.get(filename).exports
    const module = { exports: {} }; modules.set(filename, module)
    const source = ts.transpileModule(readFileSync(filename, 'utf8'), { compilerOptions: {
      module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022,
    } }).outputText
    const require = name => name === '../i18n' ? { t: value => value } : load(path.resolve(path.dirname(filename), name + '.ts'))
    vm.runInContext('(function(require,module,exports){' + source + '\n})', context, { filename })(require, module, module.exports)
    return module.exports
  }
  const models = load(fileURLToPath(new URL('./models-custom-source.ts', import.meta.url)))
  await models.setCapabilities(provider.id, 'reasoner', { supportsToolCall: true })
  assert.deepEqual(JSON.parse(JSON.stringify(writes[0].models.map(row => [row.id, row.protocol, row.enabled]))), [
    ['reasoner', 'responses', true], ['vectors', 'embeddings', false],
  ])
  assert.equal(writes[0].models[0].capabilities.supportsImages, true)
  assert.equal(writes[0].models[0].capabilities.supportsToolCall, true)
})
