export type ChannelKeyRow = { id: string; apiKey: string; name: string; enabled: boolean; models?: string[] }

export function createKeyRow(): ChannelKeyRow {
  const bytes = globalThis.crypto?.getRandomValues?.(new Uint8Array(12))
  const id = bytes ? Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')
    : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
  return { id, apiKey: '', name: '', enabled: true }
}

/** Keep row metadata attached to a stable identity when a credential is replaced or pasted. */
export function pasteKeyRows(rows: ChannelKeyRow[], id: string, text: string): ChannelKeyRow[] {
  const values = [...new Set(text.split(/[\n,]+/).map(value => value.trim()).filter(Boolean))]
  if (!values.length) return rows.map(row => row.id === id ? { ...row, apiKey: '' } : row)
  return rows.flatMap(row => row.id === id
    ? [{ ...row, apiKey: values[0], ...(row.apiKey.trim() === values[0] ? {} : { models: [] }) }, ...values.slice(1).map(apiKey => ({ ...createKeyRow(), apiKey, models: [] }))]
    : [row])
}

export type SavedKey = { accountId: string; name?: string; enabled?: boolean; tail?: string; models?: string[] }
type Group = { id: string; name?: string; enabled?: boolean; apiKeys?: string[]; accountIds?: string[];
  models?: string[]; keyEntries?: ChannelKeyRow[]; keys?: SavedKey[] }

export function keyGroupPayload(group: Group) {
  const { apiKeys, keyEntries, keys, ...rest } = group
  const entries: Array<Omit<ChannelKeyRow, 'id'>> = keyEntries || (apiKeys || []).map(apiKey => ({ apiKey, name: '', enabled: true }))
  return { ...rest,
    keyEntries: entries.filter(row => row.apiKey.trim()).map(row => ({ apiKey: row.apiKey.trim(), name: row.name.trim(), enabled: row.enabled,
      ...(row.models === undefined ? {} : { models: row.models }) })),
    ...(keys ? { keys: keys.map(({ accountId, name, enabled, models }) => ({ accountId,
      ...(name === undefined ? {} : { name }), ...(enabled === undefined ? {} : { enabled }),
      ...(models === undefined ? {} : { models }) })) } : {}),
  }
}

export function keyModelTargets(group: Group) {
  const entries = group.keyEntries || (group.apiKeys || []).map(apiKey => ({ ...createKeyRow(), apiKey }))
  return [
    ...(group.accountIds || []).map(id => {
      const key = group.keys?.find(key => key.accountId === id)
      return { choice: `saved:${id}`, name: key?.name || '', models: key?.models ?? group.models ?? [], inherited: key?.models === undefined }
    }),
    ...entries.filter(key => key.apiKey.trim()).map((key, index) => ({
      choice: `new:${index}`, name: key.name, models: key.models ?? group.models ?? [], inherited: key.models === undefined,
    })),
  ].map(target => ({ ...target, id: JSON.stringify([group.id, target.choice]) }))
}

export function applyKeyModelSelections<T extends Group>(group: T, selections: Record<string, string[]>): T {
  const selection = (choice: string) => selections[JSON.stringify([group.id, choice])]
  let index = 0
  return { ...group,
    keys: group.keys?.map(key => {
      const models = selection(`saved:${key.accountId}`)
      return models === undefined ? key : { ...key, models }
    }),
    keyEntries: group.keyEntries?.map(key => {
      if (!key.apiKey.trim()) return key
      const models = selection(`new:${index++}`)
      return models === undefined ? key : { ...key, models }
    }),
  }
}
