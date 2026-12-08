import * as React from 'react'
import { Alert, Badge, Button, Card, CardHeader, CardContent, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle, Label, MultiSelect, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Spinner, Switch } from '@ui'
import { t } from '../i18n'
import { api, errorMessage, toast } from './plugins-shared'
import { saveRequestPlugin, type RequestPluginConfig, type RequestPluginSummary, type RequestPluginView } from './request-plugin-api'

function RequestPluginDialog({ onClose, onSaved }: { onClose(): void; onSaved(): void }) {
  const [view, setView] = React.useState<RequestPluginView | null>(null)
  const [draft, setDraft] = React.useState<RequestPluginConfig | null>(null)
  const [error, setError] = React.useState('')
  const [saving, setSaving] = React.useState(false)
  const busy = React.useRef(false)
  React.useEffect(() => {
    let alive = true
    void api<RequestPluginView>('GET', '/api/request-plugins/xingchi-session-handoff').then(next => {
      if (alive) { setView(next); setDraft(next.config) }
    }).catch(reason => { if (alive) setError(errorMessage(reason)) })
    return () => { alive = false }
  }, [])
  const save = async () => {
    if (!view || !draft || busy.current) return
    if (draft.enabled && !draft.accountIds.length) { setError(t('请选择至少一个现有账号')); return }
    busy.current = true; setSaving(true); setError('')
    try {
      await saveRequestPlugin(api, { ...draft, maxAttempts: 1 }, view.revision)
      toast(t('配置已保存')); onSaved(); onClose()
    } catch (reason) { setError(errorMessage(reason)) }
    finally { busy.current = false; setSaving(false) }
  }
  const known = new Set(view?.accounts.map(account => account.id) || [])
  const options = [
    ...(view?.accounts || []).map(account => ({ value: account.id, label: account.name || account.id })),
    ...(draft?.accountIds || []).filter(id => !known.has(id)).map(id => ({ value: id, label: t('已不可用的账号：{id}', { id }) })),
  ]
  return <Dialog open onOpenChange={(open, details) => { if (!open) { if (busy.current) details.cancel(); else onClose() } }}>
    <DialogContent data-request-plugin='xingchi-session-handoff'>
      <DialogHeader><DialogTitle>{t('星驰会话续接')}</DialogTitle></DialogHeader>
      <DialogBody>
        {!draft && !error ? <Spinner /> : null}
        <p className='break-all text-xs text-subtle'>https://api.xingchiapi.com/v1/responses</p>
        <p className='text-xs text-subtle'>{t('仅用于已识别的编程客户端；普通 SDK、脚本和第三方聊天客户端不适用。星驰服务端会话计数是否重置，仍待真实账号验证。')}</p>
        <Alert>{t('仅对选中的现有星驰 Responses 账号生效。收到明确的会话轮次上限拒绝后，最多更换一次上游会话标识并保留本次完整请求历史。')}
          {' '}{t('不会压缩历史；已有服务端历史引用、禁止重放或已经输出内容时不自动恢复。')}</Alert>
        {draft ? <>
          <Label className='flex items-center justify-between gap-3'>{t('启用会话续接')}
            <Switch aria-label={t('启用会话续接')} checked={draft.enabled} disabled={saving} onCheckedChange={enabled => setDraft(current => current ? { ...current, enabled } : current)} />
          </Label>
          <Label>{t('适用账号')}</Label>
          <MultiSelect value={draft.accountIds} options={options} disabled={saving}
            aria-label={t('适用账号')} placeholder={t('选择现有账号')} searchPlaceholder={t('搜索账号')}
            onValueChange={accountIds => setDraft(current => current ? { ...current, accountIds } : current)} />
          {!view?.accounts.length ? <p className='text-xs text-subtle'>{t('没有兼容的现有账号；请先添加对应的星驰 Responses 账号。')}</p> : null}
          <Label>{t('上游会话请求头')}</Label>
          <Select value={draft.headerName} disabled={saving}
            onValueChange={headerName => { if (headerName) setDraft(current => current ? { ...current, headerName: headerName as RequestPluginConfig['headerName'] } : current) }}>
            <SelectTrigger aria-label={t('上游会话请求头')}><SelectValue>{draft.headerName}</SelectValue></SelectTrigger>
            <SelectContent>{(['session_id', 'session-id', 'x-conversation-id'] as const).map(name => <SelectItem key={name} value={name}>{name}</SelectItem>)}</SelectContent>
          </Select>
        </> : null}
        {error ? <Alert variant='destructive' role='alert'>{error}</Alert> : null}
      </DialogBody>
      <DialogFooter><Button variant='outline' disabled={saving} onClick={onClose}>{t('取消')}</Button>
        <Button disabled={!draft || saving} onClick={() => void save()}>{saving ? t('保存中…') : t('保存')}</Button></DialogFooter>
    </DialogContent>
  </Dialog>
}

export function RequestPluginsPane({ active, onCount }: { active: boolean; onCount(count: number): void }) {
  const [plugins, setPlugins] = React.useState<RequestPluginSummary[]>([])
  const [error, setError] = React.useState('')
  const [loaded, setLoaded] = React.useState(false)
  const [configOpen, setConfigOpen] = React.useState(false)
  const refresh = React.useCallback(async () => {
    try {
      const next = await api<{ plugins: RequestPluginSummary[] }>('GET', '/api/request-plugins')
      setPlugins(next.plugins); onCount(next.plugins.length); setError('')
    } catch (reason) { setError(errorMessage(reason)) }
    finally { setLoaded(true) }
  }, [onCount])
  React.useEffect(() => { if (active) void refresh() }, [active, refresh])
  if (!active) return null
  return <section className='min-w-0 flex-1 space-y-3' data-request-plugins>
    <Card><CardHeader className='flex-row items-center justify-between'><h2>{t('网关扩展')}</h2>
      <Button variant='ghost' size='sm' onClick={() => void refresh()}>{t('刷新')}</Button></CardHeader>
      <CardContent><p className='text-xs text-subtle'>{t('随网关运行的内置请求扩展，使用独立配置和账号范围。')}</p></CardContent></Card>
    {error ? <Alert variant='destructive'>{error}</Alert> : !loaded ? <Spinner /> : plugins.map(plugin => <Card key={plugin.id} data-request-plugin-card={plugin.id}>
      <CardHeader className='flex-row items-center gap-2'><h3>{plugin.id === 'xingchi-session-handoff' ? t('星驰会话续接') : plugin.name}</h3><Badge variant='outline'>{t('内置')}</Badge>
        <Badge variant={plugin.enabled ? 'success' : 'secondary'}>{plugin.enabled ? t('已启用') : t('已停用')}</Badge></CardHeader>
      <CardContent className='space-y-3'><p className='text-xs text-subtle'>{plugin.id === 'xingchi-session-handoff' ? t('仅对已选择账号的星驰 Responses 请求处理会话轮次上限；保留已有请求上下文。') : plugin.description}</p>
        <Button variant='outline' onClick={() => setConfigOpen(true)} disabled={plugin.id !== 'xingchi-session-handoff'}>{t('配置')}</Button></CardContent>
    </Card>)}
    {configOpen ? <RequestPluginDialog onClose={() => setConfigOpen(false)} onSaved={() => void refresh()} /> : null}
  </section>
}
