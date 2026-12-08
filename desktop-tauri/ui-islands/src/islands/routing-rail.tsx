import { effectiveParallelFor, type ParallelSettings } from '../../../ui-shared/routing-parallel-types'
import * as React from 'react'
export type SpecialKey = 'compact' | 'vision' | 'title'
import { Button, Empty, Input, NavItem, NavList, Sidebar, SidebarContent, SidebarFooter, SidebarGroupLabel, SidebarHeader, StatusDot } from '@ui'
import { t } from '../i18n'
import { groupDirty, type RouteGroupEditor } from './routing-group-state'
import { draftDirty, type RoutingEditorState } from './routing-editor-state'
import type { RoutingWorkspace } from './routing-types'
import { RouteIcon } from './routing-ui'
import { routingGroupMatches } from './routing-group-tools'

export function RoutingRail({ editor, groups, workspace, onModel, onGroup, onAdd, parallelSettings }: {
  parallelSettings?: ParallelSettings | null
  editor: RoutingEditorState; groups: RouteGroupEditor; workspace?: RoutingWorkspace | null
  onModel(model: string): void; onGroup(id: string): void; onAdd(): void
}) {
  const [search, setSearch] = React.useState('')
  const disabled = editor.busy || groups.busy || groups.loading
  const addDisabled = disabled || editor.loading || !(editor.draft || workspace) || !groups.data
  const query = search.trim().toLowerCase()
  const shownGroups = Object.values(groups.drafts).filter(({ group }) => routingGroupMatches(group, query, groups.data?.catalog || [], Object.values(groups.drafts).map(draft => draft.group)))
  const showGlobal = !query || t('全局默认').toLowerCase().includes(query)
  const dirtyDot = (dirty: boolean) => dirty ? <span className='routing-rail-dirty' title={t('有未保存的修改')} aria-label={t('有未保存的修改')}><StatusDot variant='warning' /></span> : undefined
  const parallelBadgeCount = (targetId: string) => {
    if (!parallelSettings?.enabled) return undefined
    const eff = effectiveParallelFor(parallelSettings, targetId)
    return eff.enabled ? t('{n}路', { n: eff.concurrency }) : undefined
  }
  return <Sidebar className='routing-config-rail'>
    <SidebarHeader className='routing-config-rail-head'><b>{t('路由配置')}</b><span>{1 + Object.keys(groups.drafts).length}</span>
      <Button variant='ghost' size='icon-sm' disabled={addDisabled} onClick={onAdd}
        title={t('新建路由组')} aria-label={t('新建路由组')}><RouteIcon name='plus' size={14} /></Button>
    </SidebarHeader>
    <div className='routing-rail-search'><Input value={search} onChange={event => setSearch(event.currentTarget.value)}
      placeholder={t('搜索路由配置')} aria-label={t('搜索路由配置')} /></div>
    <NavList render={<SidebarContent />} className='routing-config-rail-list' aria-label={t('路由配置列表')}>
      {showGlobal ? <><SidebarGroupLabel>{t('默认规则')}</SidebarGroupLabel>
        <NavItem className='routing-config-scope-item' active={!groups.selected && !editor.scope} disabled={disabled}
          trailing={dirtyDot(Boolean(editor.drafts[''] && draftDirty(editor.drafts[''])))} onClick={() => onModel('')}>
          <b>{t('全局默认')}</b><small>{t('账号启停与默认规则')}</small>
        </NavItem></> : null}
      {shownGroups.length ? <SidebarGroupLabel>{t('自定义路由组')}</SidebarGroupLabel> : null}
      {shownGroups.map(draft => <NavItem key={draft.group.id} disabled={disabled} className='routing-config-scope-item'
        active={draft.group.id === groups.selected} trailing={dirtyDot(groupDirty(draft))} onClick={() => onGroup(draft.group.id)} title={draft.group.model}>
        <b>{draft.group.name}</b><small>{draft.group.model}</small>
      </NavItem>)}
      {!showGlobal && !shownGroups.length ? <Empty>{t('没有匹配的路由配置')}</Empty> : null}
      {groups.error ? <p className='routing-config-error' role='alert'>{groups.error}<Button variant='link' disabled={groups.loading} onClick={() => void groups.load()}>{t('重新读取')}</Button></p> : null}
    </NavList>
    <SidebarFooter className='routing-config-rail-foot'>
      <Button variant='dashed' disabled={addDisabled} onClick={onAdd}><RouteIcon name='plus' size={14} />{t('新建路由组')}</Button>
    </SidebarFooter>
  </Sidebar>
}
