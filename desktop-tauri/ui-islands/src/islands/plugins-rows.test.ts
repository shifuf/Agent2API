import { describe, expect, it } from 'vitest'
import {
  findInstalledPluginStoreItem,
  formatPluginUpdatedFull,
  formatPluginUpdatedShort,
  parsePluginPublishedAtMs,
} from '../../../ui-shared/plugins-store'
import { collectorBatchItems, taskBatchItems } from '../../../ui-shared/plugins-batch-items'
import { templateLoginCheckin, type TaskPluginStoreItem } from '../../../ui-shared/task-plugins-types'
import { sortRows, type UnifiedPluginRow } from './plugins-rows'

function makeStoreRow(overrides: Partial<{
  id: string
  name: string
  downloads: number
  stars: number
  installed: boolean
  publishedAt: string | null
}>): UnifiedPluginRow {
  const id = overrides.id ?? 'test-plugin'
  const publishedAt = overrides.publishedAt ?? null
  return {
    kind: 'native-store',
    item: {
      id,
      name: overrides.name ?? id,
      description: '',
      version: '1.0.0',
      platforms: [],
      publishedAt,
    } as never,
    key: `native-store:${id}`,
    selectionKey: `pack:${id}`,
    bucket: 'community',
    installed: overrides.installed ?? false,
    updatable: false,
    errored: false,
    name: overrides.name ?? id,
    stars: overrides.stars ?? 0,
    downloads: overrides.downloads ?? 0,
    publishedAt,
    publishedAtMs: parsePluginPublishedAtMs(publishedAt),
    searchText: id,
  }
}

describe('plugins updated-time helpers', () => {
  it('parses valid ISO timestamps and falls back to 0 for missing/invalid values', () => {
    expect(parsePluginPublishedAtMs('2026-12-18T02:15:00Z')).toBe(Date.parse('2026-12-18T02:15:00Z'))
    expect(parsePluginPublishedAtMs('  2026-12-18T02:15:00Z  ')).toBe(Date.parse('2026-12-18T02:15:00Z'))
    expect(parsePluginPublishedAtMs(null)).toBe(0)
    expect(parsePluginPublishedAtMs(undefined)).toBe(0)
    expect(parsePluginPublishedAtMs('')).toBe(0)
    expect(parsePluginPublishedAtMs('not-a-date')).toBe(0)
  })

  it('formats short relative and date labels accurately', () => {
    const now = Date.parse('2026-12-18T10:00:00Z')
    expect(formatPluginUpdatedShort('2026-12-18T09:30:00Z', undefined, now)).toBe('刚刚更新')
    expect(formatPluginUpdatedShort('2026-12-18T06:00:00Z', undefined, now)).toBe('4 小时前更新')
    expect(formatPluginUpdatedShort('2026-12-15T10:00:00Z', undefined, now)).toBe('3 天前更新')
    expect(formatPluginUpdatedShort('2026-10-05T10:00:00Z', undefined, now)).toBe('10-05 更新')
    expect(formatPluginUpdatedShort('2025-11-20T10:00:00Z', undefined, now)).toBe('2025-11-20 更新')
    expect(formatPluginUpdatedShort(null, undefined, now)).toBeNull()
    expect(formatPluginUpdatedShort('invalid', undefined, now)).toBeNull()
  })

  it('formats full timestamp for tooltips and returns null for invalid values', () => {
    expect(formatPluginUpdatedFull('2026-12-18T02:15:00Z')).toMatch(/^\d{4}-\d{2}-\d{2} \d{2}:\d{2}$/)
    expect(formatPluginUpdatedFull(null)).toBeNull()
    expect(formatPluginUpdatedFull('')).toBeNull()
  })
})

describe('sortRows with updated sort key', () => {
  it('sorts by publishedAt descending and places items without timestamps last', () => {
    const rows: UnifiedPluginRow[] = [
      makeStoreRow({ id: 'no-date-high-dl', name: 'NoDateHigh', downloads: 99999, publishedAt: null }),
      makeStoreRow({ id: 'old', name: 'Old', downloads: 5000, publishedAt: '2026-11-01T00:00:00Z' }),
      makeStoreRow({ id: 'newest', name: 'Newest', downloads: 10, publishedAt: '2026-12-18T02:00:00Z' }),
      makeStoreRow({ id: 'mid-low-dl', name: 'MidLow', downloads: 100, publishedAt: '2026-12-10T00:00:00Z' }),
      makeStoreRow({ id: 'mid-high-dl', name: 'MidHigh', downloads: 800, publishedAt: '2026-12-10T00:00:00Z' }),
      makeStoreRow({ id: 'no-date-low-dl', name: 'NoDateLow', downloads: 50, publishedAt: null }),
    ]

    const sorted = sortRows(rows, 'updated')
    expect(sorted.map(r => r.name)).toEqual([
      'Newest',
      'MidHigh',
      'MidLow',
      'Old',
      'NoDateHigh',
      'NoDateLow',
    ])
  })
})

describe('same-ID plugins from different sources', () => {
  const official = { id: 'same-id', sourceKind: 'official' }
  const community = { id: 'same-id', sourceKind: 'community_wasm', repository: 'Owner/Plugin' }
  const customA = { id: 'same-id', sourceKind: 'custom_source', sourceId: 'source-a' }
  const customB = { id: 'same-id', sourceKind: 'custom_source', sourceId: 'source-b' }

  it('matches installed sources regardless of catalog ordering and supports legacy source fields', () => {
    for (const items of [[official, community, customA, customB], [customB, customA, community, official]]) {
      expect(findInstalledPluginStoreItem(items, 'same-id', { signed: true })).toBe(official)
      expect(findInstalledPluginStoreItem(items, 'same-id', { signed: false, source: 'official' })).toBe(official)
      expect(findInstalledPluginStoreItem(items, 'same-id', {
        signed: false, sourceInfo: { kind: 'community_wasm', repository: 'owner/plugin' },
      })).toBe(community)
      expect(findInstalledPluginStoreItem(items, 'same-id', {
        signed: true, sourceInfo: { kind: 'custom_source', source_id: 'source-a', source_name: 'A', catalog_url: '' },
      })).toBe(customA)
      expect(findInstalledPluginStoreItem(items, 'same-id', {
        signed: false, sourceInfo: { kind: 'custom_source', source_id: 'source-b', source_name: 'B', catalog_url: '' },
      })).toBe(customB)
      expect(findInstalledPluginStoreItem(items, 'same-id', { signed: false, source: 'local' })).toBeUndefined()
      expect(findInstalledPluginStoreItem(items, 'same-id', {
        signed: false, sourceInfo: { kind: 'github_repo', repository: 'owner/plugin' },
      })).toBeUndefined()
      expect(findInstalledPluginStoreItem(items, 'same-id', {
        signed: false, sourceInfo: { kind: 'custom_source', source_id: 'missing', source_name: '', catalog_url: '' },
      })).toBeUndefined()
    }
    const legacyItem = { id: 'legacy' }
    expect(findInstalledPluginStoreItem([legacyItem], 'legacy', { signed: true })).toBe(legacyItem)
  })

  it('keeps task and collector updates available when another source requires a newer host', () => {
    const plugin = { ...templateLoginCheckin(), id: 'same-id', signed: true, sourceInfo: { kind: 'official' as const } }
    const compatible: TaskPluginStoreItem = {
      ...official, sourceKind: 'official', name: 'Official', description: '', version: '2.0.0',
      icon: null, homepage: null, page: null, notes: null, publishedAt: null, prerelease: false,
      requireSigned: true, installed: true, updatable: true, hostCompatible: true,
      asset: { target: 'task-script', url: 'https://example.test/task.zip', size: 2 },
    }
    const incompatible: TaskPluginStoreItem = {
      ...compatible, ...customB, sourceKind: 'custom_source', hostCompatible: false, upgradeAppRequired: true,
      asset: { target: 'task-script', url: 'https://other.example.test/task.zip', size: 3 },
    }
    for (const store of [[compatible, incompatible], [incompatible, compatible]]) {
      const updates = [{ id: 'same-id', current: '1.0.0', latest: '2.0.0', sourceKind: 'official' as const }]
      const taskRows = taskBatchItems({ plugins: [plugin], store, updates }, key => key)
      const collectorRows = collectorBatchItems({
        packs: [{ ...plugin, packId: plugin.id }],
        store: store.map(item => ({ ...item, version: item.version ?? undefined, icon: item.icon ?? undefined })),
        updates,
      }, 'server', '/api/local-collectors', key => key)
      expect(taskRows[0]).toMatchObject({ updatable: true, size: 2 })
      expect(collectorRows[0]).toMatchObject({ updatable: true, size: 2 })
    }
  })
})
