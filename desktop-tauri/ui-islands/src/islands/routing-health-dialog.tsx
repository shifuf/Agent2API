import * as React from 'react'
import { Badge, Button, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle, Empty, Input, Spinner } from '@ui'
import { t } from '../i18n'
import { callJson } from './assistant-api'
import { errorMessage, notify, type RouteGroups } from './routing-types'
import { RoutingSelect } from './routing-select'
import { formatDuration, RouteIcon, timeText } from './routing-ui'

type FrozenEntry = {
  id: string; model: string; groupId: string | null; groupName: string
  memberId: string; memberPath: string[]; memberName: string
  provider: string; providerLabel: string; upstreamModel: string
  failures: number; frozenUntil: number; manual?: boolean
}
type FrozenSnapshot = { entries: FrozenEntry[]; now: number }
function serverIdentity() {
  return (window as unknown as { workbuddyDesktop?: { serverIdentity?(): string } }).workbuddyDesktop?.serverIdentity?.()
}

export function RoutingHealthDialog({ model, onClose }: { model?: string; onClose(): void }) {
  const [entries, setEntries] = React.useState<FrozenEntry[]>([])
  const [groups, setGroups] = React.useState<RouteGroups['groups']>([])
  const [target, setTarget] = React.useState('')
  const [providerLabels, setProviderLabels] = React.useState<Record<string, string>>({})
  const [now, setNow] = React.useState(Date.now())
  const [search, setSearch] = React.useState('')
  const [busy, setBusy] = React.useState('')
  const [loading, setLoading] = React.useState(true)
  const [error, setError] = React.useState('')
  const offset = React.useRef(0)
  const loadedServer = React.useRef<string | undefined>(undefined)
  const sequence = React.useRef(0)
  const busyRef = React.useRef('')
  const load = React.useCallback(async () => {
    const version = ++sequence.current
    const identity = serverIdentity()
    setLoading(true)
    try {
      const result = await callJson<FrozenSnapshot>('GET', `/api/routing/health${model ? `?model=${encodeURIComponent(model)}` : ''}`)
      const catalog = await callJson<RouteGroups>('GET', '/api/routing/groups')
      if (version !== sequence.current || identity !== serverIdentity()) return
      setGroups(catalog.groups)
      setProviderLabels(Object.fromEntries(catalog.catalog.map(choice => [choice.provider, choice.providerLabel])))
      loadedServer.current = identity
      offset.current = result.now - Date.now()
      setEntries(result.entries); setNow(result.now); setError('')
    } catch (failure) {
      if (version === sequence.current) setError(errorMessage(failure))
    } finally { if (version === sequence.current) setLoading(false) }
  }, [model])
  React.useEffect(() => {
    void load()
    const timer = window.setInterval(() => {
      if (document.hidden) return
      if (loadedServer.current !== serverIdentity()) { setEntries([]); if (!busyRef.current) void load(); return }
      setNow(Date.now() + offset.current)
    }, 1000)
    const poll = window.setInterval(() => { if (!document.hidden && !busyRef.current) void load() }, 5000)
    return () => { sequence.current++; window.clearInterval(timer); window.clearInterval(poll) }
  }, [load])
  const active = entries.filter(entry => entry.manual || entry.frozenUntil > now)
  const targets = groups.filter(row => !model || row.group.model === model).flatMap(row => row.group.members
    .filter(member => member.included && !member.frozen && !member.group)
    .map(member => ({ value: JSON.stringify([row.group.id, member.id]), label: row.group.name + ' · ' + (providerLabels[member.provider] || member.provider) + ' · ' + member.model })))
  const freeze = async () => {
    if (!target || busyRef.current || loadedServer.current !== serverIdentity()) return
    const [groupId, memberId] = JSON.parse(target) as string[]
    const row = groups.find(row => row.group.id === groupId)
    if (!row) return
    busyRef.current = 'freeze'; setBusy('freeze'); setError(''); sequence.current++
    try {
      const group = { ...row.group, members: row.group.members.map(member => member.id === memberId ? { ...member, frozen: true } : member) }
      await callJson('PUT', '/api/routing/groups', { id: groupId, group, revision: row.revision })
      setTarget('')
      notify(t('已手动冻结模型，解除后恢复参与资格'))
      await load()
    } catch (failure) { setError(errorMessage(failure)) }
    finally { busyRef.current = ''; setBusy('') }
  }
  const visible = active.filter(entry => `${entry.model} ${entry.groupName} ${entry.memberName} ${entry.providerLabel} ${entry.memberPath.join(' ')}`.toLowerCase().includes(search.toLowerCase()))
  const recover = async (entry: FrozenEntry) => {
    if (busyRef.current) return
    if (loadedServer.current !== serverIdentity()) { setEntries([]); await load(); return }
    const identity = loadedServer.current
    busyRef.current = entry.id; setBusy(entry.id); setError('')
    // Invalidate a previous list request, which must not put the cleared row back.
    sequence.current++
    try {
      await callJson('POST', '/api/routing/health/recover', { id: entry.id, model: entry.model })
      if (identity !== serverIdentity()) { setEntries([]); return }
      setEntries(current => current.filter(item => item.id !== entry.id))
      notify(t('已解除渠道冻结，后续请求将重新尝试此渠道'))
      await load()
    } catch (failure) { setError(errorMessage(failure)) }
    finally { busyRef.current = ''; setBusy('') }
  }
  return <Dialog open onOpenChange={open => { if (!open && !busy) onClose() }}>
    <DialogContent className='w-[min(820px,calc(100vw-32px))]'>
      <DialogHeader><RouteIcon name='lock' /><DialogTitle>{t('渠道冻结')} · {model || t('全部模型')}</DialogTitle>
        <Button variant='ghost' size='sm' disabled={!!busy || loading} onClick={() => void load()}>{t('刷新')}</Button>
      </DialogHeader>
      <DialogBody>
        <div className='flex items-end gap-3'>
          <RoutingSelect label={t('手动冻结模型')} value={target} disabled={!!busy || loading}
            options={[['', t('选择路由模型')], ...targets.map(item => [item.value, item.label] as [string, string])]}
            onChange={setTarget} />
          <Button variant='outline' disabled={!target || !!busy || loading} onClick={() => void freeze()}>{t('冻结模型')}</Button>
        </div>
        <p className='text-xs text-muted-foreground'>{t('手动冻结保存在当前路由成员配置中，重启后仍有效，解除前不参与转发。')}</p>
        <div className='flex flex-wrap items-center gap-2'><Badge variant='warning' shape='tag'>{t('{n} 条冻结渠道', { n: active.length })}</Badge>
          <span className='text-xs text-muted-foreground'>{t('连续失败两次后暂时冻结，到期自动恢复')}</span></div>
        <p className='text-xs text-muted-foreground'>{t('这里显示当前网关的渠道冻结。同一路由成员的所有账号和 Key 共用冻结；手动解除会清除连续失败记录，后续请求可重新尝试，不会重放已失败的请求。')}</p>
        <Input aria-label={t('搜索冻结渠道')} placeholder={t('搜索路由模型、路由组或提供商')} value={search} onChange={event => setSearch(event.currentTarget.value)} />
        <div className='flex flex-col' aria-busy={loading}>{visible.map(entry => <div key={entry.id} className='grid grid-cols-[minmax(0,1fr)_auto] items-center gap-3 border-b border-border py-3'>
          <div className='col-span-2 flex min-w-0 flex-col gap-1 sm:col-span-1'>
            <b className='break-words text-sm'>{entry.groupName}</b>
            <span className='break-all text-xs text-muted-foreground'>{entry.model}</span>
            <span className='break-words text-sm'>{entry.memberName}</span>
            <span className='break-words text-xs text-muted-foreground'>{t('成员：{member}', { member: entry.memberPath.join(' / ') })} · {entry.manual ? t('手动冻结') : t('连续失败 {n} 次', { n: entry.failures })}</span>
          </div>
          <div className='col-span-2 flex flex-wrap items-center justify-between gap-3 sm:col-span-1 sm:justify-end'>
            {entry.manual ? <span className='text-xs text-muted-foreground'>{t('等待手动解除')}</span> : <div className='text-xs text-muted-foreground'><b className='font-mono text-sm text-foreground'>{formatDuration(entry.frozenUntil - now)}</b> {t('后自动恢复')}
              <span className='mt-1 block'>{t('截止：{time}', { time: timeText(entry.frozenUntil) })}</span></div>}
            <Button variant='outline' size='sm' disabled={!!busy} onClick={() => void recover(entry)}>{busy === entry.id ? <Spinner /> : t('解除冻结')}</Button>
          </div>
        </div>)}
          {!visible.length ? <Empty>{loading ? <Spinner /> : search ? t('没有匹配的冻结渠道') : t('当前没有冻结渠道')}</Empty> : null}
        </div>
        {error ? <p role='alert' className='text-xs text-destructive'>{error}</p> : null}
      </DialogBody>
      <DialogFooter><Button disabled={!!busy} onClick={onClose}>{t('完成')}</Button></DialogFooter>
    </DialogContent>
  </Dialog>
}
