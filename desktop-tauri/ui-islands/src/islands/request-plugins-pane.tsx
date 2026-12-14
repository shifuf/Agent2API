import * as React from 'react'
import { Alert, Badge, Button, Card, CardHeader, CardContent, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle, Input, Label, MultiSelect, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Spinner, Switch } from '@ui'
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
      <DialogHeader><DialogTitle>{t('星驰会话续接 · 百轮守护')}</DialogTitle></DialogHeader>
      <DialogBody>
        {!draft && !error ? <Spinner /> : null}
        <p className='text-xs text-subtle'>{t('使用百轮守护原始算法，在发送前按轮数或预估 token 折叠历史，保留近期工具交互。')}</p>
        <a className='text-xs underline' href='https://github.com/q80480305/xingchi-turn-guard' target='_blank' rel='noreferrer'>xingchi-turn-guard v1.2.0 · MIT</a>
        <Alert>{t('默认超过 85 轮时生成锚点摘要，保留至少 30 轮近期交互。交接模式默认保留至少 12 轮。压缩只作用于本次发往上游的请求副本。')}</Alert>
        {draft ? <>
          <Label className='flex items-center justify-between gap-3'>{t('启用会话续接')}
            <Switch aria-label={t('启用会话续接')} checked={draft.enabled} disabled={saving} onCheckedChange={enabled => setDraft(current => current ? { ...current, enabled } : current)} />
          </Label>
          <Label>{t('按轮数压缩账号')}</Label>
          <MultiSelect value={draft.accountIds.filter(id => !draft.tokenAccountIds.includes(id))} options={options} disabled={saving}
            aria-label={t('按轮数压缩账号')} placeholder={t('选择现有账号')} searchPlaceholder={t('搜索账号')}
            onValueChange={ids => setDraft(current => current ? { ...current, accountIds: [...ids, ...current.tokenAccountIds.filter(id => !ids.includes(id))], tokenAccountIds: current.tokenAccountIds.filter(id => !ids.includes(id)) } : current)} />
          <Label>{t('按 token 压缩账号')}</Label>
          <MultiSelect value={draft.tokenAccountIds} options={options} disabled={saving}
            aria-label={t('按 token 压缩账号')} placeholder={t('选择现有账号')} searchPlaceholder={t('搜索账号')}
            onValueChange={ids => setDraft(current => current ? { ...current, accountIds: [...current.accountIds.filter(id => !current.tokenAccountIds.includes(id) && !ids.includes(id)), ...ids], tokenAccountIds: ids } : current)} />
          {!view?.accounts.length ? <p className='text-xs text-subtle'>{t('请先添加使用 Responses、Chat Completions 或 Anthropic 协议的账号。')}</p> : null}
          <Label>{t('轮数压缩模式')}</Label>
          <Select value={draft.mode} disabled={saving}
            onValueChange={mode => { if (mode) setDraft(current => current ? { ...current, mode: mode as RequestPluginConfig['mode'] } : current) }}>
            <SelectTrigger aria-label={t('轮数压缩模式')}><SelectValue>{draft.mode === 'checkpoint' ? t('锚点摘要') : draft.mode === 'handoff' ? t('轻量交接') : t('暂停')}</SelectValue></SelectTrigger>
            <SelectContent><SelectItem value='checkpoint'>{t('锚点摘要')}</SelectItem><SelectItem value='handoff'>{t('轻量交接')}</SelectItem><SelectItem value='paused'>{t('暂停')}</SelectItem></SelectContent>
          </Select>
          {([
            ['maxTurns', '触发轮数', 20, 98], ['keepRecentTurns', '锚点保留轮数', 4, draft.maxTurns - 5],
            ['handoffKeepTurns', '交接保留轮数', 4, draft.maxTurns - 5],
            ['openMindsTokenBudget', '预估 token 阈值', 100000, 300000], ['openMindsFoldStep', '每批折叠 token 数', 10000, 80000],
            ['maxDigestChars', '摘要字符上限', 2000, 60000],
          ] as const).map(([field, label, min, max]) => <Label key={field}>{t(label)}
            <Input type='number' min={min} max={max} value={draft[field]} disabled={saving}
              aria-label={t(label)} onChange={event => { const value = Number(event.target.value); setDraft(current => current ? { ...current, [field]: value } : current) }} />
          </Label>)}
          {([
            ['turnGuardEnabled', '启用轮数压缩'], ['openMindsEnabled', '启用 token 压缩'],
            ['rotateCacheKey', '轮换会话缓存键'], ['logCompactions', '记录压缩日志'],
          ] as const).map(([field, label]) => <Label key={field} className='flex items-center justify-between gap-3'>{t(label)}
            <Switch aria-label={t(label)} checked={draft[field]} disabled={saving}
              onCheckedChange={value => setDraft(current => current ? { ...current, [field]: value } : current)} />
          </Label>)}
          <p className='text-xs text-subtle'>{t('同一账号只使用一种策略。token 压缩只处理 Responses 请求。暂停会保留已选账号和参数。')}</p>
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
      <CardHeader className='flex-row items-center gap-2'><h3>{plugin.id === 'xingchi-session-handoff' ? t('星驰会话续接 · 百轮守护') : plugin.name}</h3><Badge variant='outline'>{t('内置')}</Badge>
        <Badge variant={plugin.enabled ? 'success' : 'secondary'}>{plugin.enabled ? t('已启用') : t('已停用')}</Badge></CardHeader>
      <CardContent className='space-y-3'><p className='text-xs text-subtle'>{plugin.id === 'xingchi-session-handoff' ? t('使用百轮守护原始算法，在发送前按轮数或预估 token 折叠历史，保留近期工具交互。') : plugin.description}</p>
        <Button variant='outline' onClick={() => setConfigOpen(true)} disabled={plugin.id !== 'xingchi-session-handoff'}>{t('配置')}</Button></CardContent>
    </Card>)}
    {configOpen ? <RequestPluginDialog onClose={() => setConfigOpen(false)} onSaved={() => void refresh()} /> : null}
  </section>
}
