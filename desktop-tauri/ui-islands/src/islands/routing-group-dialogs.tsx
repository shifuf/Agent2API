import * as React from 'react'
import { Button, Checkbox, Dialog, DialogBody, DialogContent, DialogFooter, DialogHeader, DialogTitle, Empty, SegmentedControl } from '@ui'
import { t } from '../i18n'
import { displayNameOf, providerOf } from './accounts-domain'
import type { AccountRecord, AccountSorting } from './accounts-shared'
import { RouteIcon } from './routing-ui'
import type { RouteGroup, RouteKind, RouteMember, RouteMemberAccountScope, RouteModelChoice } from './routing-types'
import { accountCanRouteModel, createRouteMembers, effectiveMemberAccountIds, memberAccountScope, newRouteId, normalizeRouteModel, normalizedMatchers, routeGroupFieldsError, routeModelKey, RoutingGroupForm, ROUTING_MEMBER_LIMIT, type RoutingGroupFields } from './routing-group-form'
import { RoutingSelect } from './routing-select'
import { RoutingModelPicker } from './routing-model-picker'

export function RoutingGroupDialog({ group, reserved, onSave, onClose }: {
  group: RouteGroup; reserved: RouteGroup[]; onSave(group: RouteGroup): void; onClose(): void
}) {
  const [fields, setFields] = React.useState<RoutingGroupFields>({ name: group.name, model: group.model, description: group.description, ownedBy: group.ownedBy || '', matchers: group.matchers || [] })
  const [error, setError] = React.useState('')
  const save = () => {
    const message = routeGroupFieldsError(fields, reserved, group.id)
    if (message) { setError(message); return }
    const ownedBy = (fields.ownedBy || '').trim()
    const matchers = normalizedMatchers(fields)
    onSave({ ...group, name: fields.name.trim(), model: normalizeRouteModel(fields.model), description: fields.description.trim(), ownedBy: ownedBy || undefined, matchers: matchers.length ? matchers : undefined })
    onClose()
  }
  return <Dialog open onOpenChange={open => { if (!open) onClose() }}><DialogContent className='w-[min(600px,calc(100vw-40px))]'>
    <DialogHeader><RouteIcon name='route' /><DialogTitle>{t('编辑路由组')}</DialogTitle></DialogHeader>
    <DialogBody>
      <p className='routing-config-note'>{t('把不同提供商、不同模型组合成一个入口。客户端使用对外模型 ID 发起请求。')}</p>
      <RoutingGroupForm value={fields} onChange={setFields} />
      {error ? <p className='routing-config-error' role='alert'>{error}</p> : null}
    </DialogBody><DialogFooter><Button variant='outline' onClick={onClose}>{t('取消')}</Button><Button onClick={save}>{t('应用到草稿')}</Button></DialogFooter>
  </DialogContent></Dialog>
}

export function RoutingMemberDialog({ choices, members, accounts, onAdd, onClose, groups = [], currentId = '', routeKind = 'chat' }: {
  choices: RouteModelChoice[]; members: RouteMember[]; accounts: AccountRecord[]; onAdd(members: RouteMember[]): void; onClose(): void; groups?: RouteGroup[]; currentId?: string; routeKind?: RouteKind
}) {
  const [selected, setSelected] = React.useState<string[]>([])
  const [kind, setKind] = React.useState<'models' | 'groups'>('models')
  const [selectedGroups, setSelectedGroups] = React.useState<string[]>([])
  const options = choices.filter(choice => (choice.kind || 'chat') === routeKind && choice.accountCount > 0)
  const joined = members.filter(member => member.included).map(routeModelKey)
  const byKey = new Map(options.map(choice => [routeModelKey(choice), choice]))
  const picked = selected.flatMap(key => { const choice = byKey.get(key); return choice ? [choice] : [] })
  const containsCurrent = (id: string, seen = new Set<string>()): boolean => {
    if (id === currentId) return true
    if (seen.has(id)) return false
    seen.add(id)
    return groups.find(group => group.id === id)?.members.some(member => member.group && containsCurrent(member.group, seen)) || false
  }
  const nested = groups.filter(group => (group.kind || 'chat') === routeKind && !containsCurrent(group.id) && !members.some(member => member.group === group.id))
  const count = kind === 'models' ? picked.length : selectedGroups.length
  const limit = Math.max(0, ROUTING_MEMBER_LIMIT - members.length + members.filter(member => !member.included).length)
  const addedCount = kind === 'models' ? picked.filter(choice => !members.some(member => routeModelKey(member) === routeModelKey(choice))).length : selectedGroups.length
  const exceedsLimit = members.length + addedCount > ROUTING_MEMBER_LIMIT
  const add = () => {
    if (!count || count > limit || exceedsLimit) return
    onAdd(kind === 'models' ? createRouteMembers(picked, accounts).map(member => {
      const existing = members.find(item => item.provider === member.provider && item.model.toLowerCase() === member.model.toLowerCase())
      return existing ? { ...existing, included: true } : member
    }) : selectedGroups.map(group => ({ id: newRouteId(), provider: '', model: '', accounts: [], group, included: true, weight: 1 })))
    onClose()
  }
  return <Dialog open onOpenChange={open => { if (!open) onClose() }}><DialogContent className='routing-create-dialog routing-source-create-dialog'>
    <DialogHeader><DialogTitle>{t('添加参与模型')}</DialogTitle></DialogHeader><DialogBody>
      <p className='routing-config-note'>{t('可以跨提供商、跨模型多选。同一提供商也可以加入不同模型。')}</p>
      <SegmentedControl aria-label={t('成员类型')} value={kind} onValueChange={setKind} options={[{ value: 'models', label: t('上游模型') }, { value: 'groups', label: t('嵌套路由组') }]} />
      {kind === 'models' ? <RoutingModelPicker choices={options} selected={selected} onChange={setSelected} limit={limit} joined={joined} /> : <div className='routing-magpie-rules'>{nested.map(group => <label key={group.id} className='routing-group-picker-row'>
        <Checkbox checked={selectedGroups.includes(group.id)} disabled={!selectedGroups.includes(group.id) && count >= limit} onCheckedChange={on => setSelectedGroups(current => on ? [...current, group.id] : current.filter(id => id !== group.id))} />
        <div><b>{group.name}</b><small>{group.model}</small></div></label>)}{!nested.length ? <Empty>{t('没有可嵌套的路由组')}</Empty> : null}</div>}
      <p className='routing-config-note'>{t('仅列出与当前路由接口一致的上游模型和路由组。')}</p>
    </DialogBody><DialogFooter><Button variant='outline' onClick={onClose}>{t('取消')}</Button><Button disabled={!count || count > limit || exceedsLimit} onClick={add}>{t('添加')} · {count}</Button></DialogFooter>
  </DialogContent></Dialog>
}

export function RoutingMemberAccounts({ member, accounts, sorting, onSave, onClose }: {
  member: RouteMember; accounts: AccountRecord[]; sorting?: AccountSorting | null
  onSave(patch: { accountScope: RouteMemberAccountScope; accounts: string[]; excludedAccounts: string[] }): void
  onClose(): void
}) {
  const [scope, setScope] = React.useState<RouteMemberAccountScope>(() => memberAccountScope(member))
  const [selected, setSelected] = React.useState<string[]>(() => [...member.accounts])
  const [excluded, setExcluded] = React.useState<string[]>(() => [...(member.excludedAccounts || [])])
  const followGroup = member.accountOrderMode !== 'manual'
  const available = accounts.filter(account => providerOf(account) === member.provider
    && (accountCanRouteModel(account, member.model) || selected.includes(account.id) || excluded.includes(account.id)))
  const liveOrder = followGroup ? sorting?.accountOrder?.[member.provider] : undefined
  const joinedIds = effectiveMemberAccountIds(
    { provider: member.provider, model: member.model, accountScope: scope, accounts: selected, excludedAccounts: excluded, accountOrderMode: member.accountOrderMode },
    available,
    liveOrder,
  )
  const joinedSet = new Set(joinedIds)
  const order = [...new Set([...joinedIds, ...(liveOrder || []), ...available.map(account => account.id)])]
    .filter(id => joinedSet.has(id) || available.some(account => account.id === id))
  const switchScope = (nextScope: RouteMemberAccountScope) => {
    if (nextScope === scope) return
    if (nextScope === 'selected') {
      setSelected(joinedIds)
      setExcluded([])
    } else {
      setExcluded([])
    }
    setScope(nextScope)
  }
  const move = (id: string, direction: number) => {
    const next = [...joinedIds], index = next.indexOf(id), to = index + direction
    if (index >= 0 && to >= 0 && to < next.length) {
      const moved = next[index]
      next[index] = next[to]
      next[to] = moved
      setSelected(next)
    }
  }
  const toggle = (id: string, on: boolean) => {
    if (scope === 'all') {
      if (on) {
        setExcluded(current => current.includes(id) ? current : [...current, id])
        setSelected(current => current.filter(value => value !== id))
      } else {
        setExcluded(current => current.filter(value => value !== id))
      }
      return
    }
    setExcluded(current => current.filter(value => value !== id))
    setSelected(current => on ? current.filter(value => value !== id) : [...current, id])
  }
  return <Dialog open onOpenChange={open => { if (!open) onClose() }}><DialogContent className='w-[min(680px,calc(100vw-40px))]'>
    <DialogHeader><DialogTitle>{t('参与账号')} · {member.model}</DialogTitle></DialogHeader><DialogBody>
      <div className='mb-3 flex flex-wrap items-center justify-between gap-2'>
        <span className='text-sm font-medium'>{t('账号范围')}</span>
        <RoutingSelect label={t('账号范围')} value={scope}
          options={[
            ['all', t('自动包含渠道全部账号（跟随新增）')],
            ['selected', t('仅使用手动指定的账号')],
          ]}
          onChange={value => switchScope(value as RouteMemberAccountScope)} />
      </div>
      <p className='text-sm text-muted-foreground'>{scope === 'all'
        ? t('自动包含该提供商下所有已启用账号，后续新增的账号也会自动加入；可在下方排除个别不需要的账号。')
        : t('只影响这个路由成员，不改变账号启用状态，也不影响其他模型。新增账号需要手动加入。')}</p>
      <div className='routing-model-picker'>{order.map(id => {
        const account = available.find(item => item.id === id), on = joinedSet.has(id), index = joinedIds.indexOf(id)
        return <div className='routing-group-picker-row' key={id}>
          <div><b>{account ? displayNameOf(account) : t('账号已移除')}</b><small>{account?.enabled === false ? t('账号已禁用') : on ? t('参与本路由') : t('未参与本路由')}</small></div>
          <Button variant='ghost' size='icon' disabled={followGroup || !on || index === 0} title={followGroup ? t('当前跟随提供商组顺序') : t('提高优先级')} aria-label={t('提高优先级')} onClick={() => move(id, -1)}><RouteIcon name='arrowUp' /></Button>
          <Button variant='ghost' size='icon' disabled={followGroup || !on || index === joinedIds.length - 1} title={followGroup ? t('当前跟随提供商组顺序') : t('降低优先级')} aria-label={t('降低优先级')} onClick={() => move(id, 1)}><RouteIcon name='arrowDown' /></Button>
          <Button variant={on ? 'ghost' : 'outline'} size='sm' disabled={!account && !on} onClick={() => toggle(id, on)}>{on ? t('移出本路由') : t('加入路由')}</Button>
        </div>
      })}{!order.length ? <Empty>{t('该提供商没有账号，请先到账号页添加。')}</Empty> : null}</div>
    </DialogBody><DialogFooter><Button variant='outline' onClick={onClose}>{t('取消')}</Button><Button onClick={() => { onSave({ accountScope: scope, accounts: selected, excludedAccounts: scope === 'all' ? excluded : [] }); onClose() }}>{t('应用到草稿')}</Button></DialogFooter>
  </DialogContent></Dialog>
}
