export type ChannelKeyRow = { id: string; apiKey: string; name: string; enabled: boolean }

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
    ? [{ ...row, apiKey: values[0] }, ...values.slice(1).map(apiKey => ({ ...createKeyRow(), apiKey }))]
    : [row])
}

type SavedKey = { accountId: string; name?: string; enabled?: boolean; tail?: string }
type Group = { id: string; name?: string; enabled?: boolean; apiKeys?: string[]; accountIds?: string[];
  models?: string[]; keyEntries?: ChannelKeyRow[]; keys?: SavedKey[] }

export function keyGroupPayload(group: Group) {
  const { apiKeys, keyEntries, keys, ...rest } = group
  const entries = keyEntries || (apiKeys || []).map(apiKey => ({ apiKey, name: '', enabled: true }))
  return { ...rest,
    keyEntries: entries.filter(row => row.apiKey.trim()).map(row => ({ apiKey: row.apiKey.trim(), name: row.name.trim(), enabled: row.enabled })),
    ...(keys ? { keys: keys.map(({ accountId, name, enabled }) => ({ accountId,
      ...(name === undefined ? {} : { name }), ...(enabled === undefined ? {} : { enabled }) })) } : {}),
  }
}
