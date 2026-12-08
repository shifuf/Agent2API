export type RequestPluginConfig = {
  enabled: boolean
  accountIds: string[]
  headerName: 'session_id' | 'session-id' | 'x-conversation-id'
  maxAttempts: 1
}

export type RequestPluginSummary = {
  id: string
  name: string
  description: string
  runtime: 'host'
  enabled: boolean
}

export type RequestPluginView = {
  plugin: RequestPluginSummary
  config: RequestPluginConfig
  revision: string
  accounts: Array<{ id: string; name: string; provider: string; enabled: boolean }>
}

export type RequestPluginRequest = <T>(method: string, path: string, body?: unknown, options?: { retry: 'never' }) => Promise<T>

export async function saveRequestPlugin(request: RequestPluginRequest, config: RequestPluginConfig, revision: string): Promise<RequestPluginView> {
  if (config.enabled && !config.accountIds.length) throw new Error('请选择至少一个现有账号')
  return request<RequestPluginView>('PUT', '/api/request-plugins/xingchi-session-handoff', { config, revision }, { retry: 'never' })
}
