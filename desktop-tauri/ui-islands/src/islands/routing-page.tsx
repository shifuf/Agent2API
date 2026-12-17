import { IslandErrorBoundary } from '../island-error-boundary'
import { RoutingParallelPanel } from '../../../ui-shared/routing-parallel-panel'
import { PARALLEL_POLICY_CHANGED, withTargetOverride, type ParallelOverride, type ParallelPolicyView } from '../../../ui-shared/routing-parallel-types'
import { routingParallelApi } from './routing-parallel-api'
import { target } from './desktop-connection'
import * as React from 'react'
import { RoutingUpstreamPanel } from './routing-upstream-panel'
import { mountOnPage } from '../island-lazy'
import { createRoot } from 'react-dom/client'
import { Dialog, DialogContent, DialogBody, DialogHeader, DialogTitle, Badge, Button, Empty, SegmentedControl, Spinner, confirmDialog } from '@ui'
import { t } from '../i18n'
import { AccountSettingsDialog } from './accounts-settings-dialog'
import type { AccountSorting } from './accounts-shared'
import { getStore, subscribe } from './accounts-store'
import { adoptAccountSorting } from './accounts-sort'
import { GroupSettingsDialog } from './accounts-group-settings'
import { RoutingSettingsDialog } from './routing-settings'
import { RoutingStickyDialog } from './routing-sticky'
import { RoutingHealthDialog } from './routing-health-dialog'
import { TitleRouteSettings } from './routing-title-dialog'
import { VisionAssistSettings } from './routing-vision-dialog'
import { callJson } from './assistant-api'
import { RoutingConfigPanel } from './routing-config-panel'
import { RoutingGroupPanel } from './routing-group-panel'
import { RoutingGroupsDashboard } from './routing-groups-dashboard'
import { RoutingCreateDialog } from './routing-create-dialog'
import { useRouteGroups } from './routing-group-state'
import { useRoutingAccounts } from './routing-accounts'
import { RoutingRail } from './routing-rail'
import { RoutingExecTimeline } from './routing-exec-timeline'
import { RoutingRequestList } from './routing-request-list'
import { useRoutingReplay } from './routing-replay-state'
import { draftDirty, useRoutingEditor } from './routing-editor-state'
import { RouteIcon, stickyLabel, strategyLabel } from './routing-ui'
import { isTraceRunning, requestKey } from './routing-trace-model'
import { bridge, errorMessage, host, type ReplayRow, type RoutingWorkspace } from './routing-types'

let requestTrace: ((row?: ReplayRow | null) => void) | undefined
let refreshWorkspace: (() => void) | undefined

export function RoutingPage() {
  const [mode, setMode] = React.useState<'config' | 'replay' | 'upstream'>('config')
  const [parallelView, setParallelView] = React.useState<ParallelPolicyView | null>(null)
  const [parallelOpen, setParallelOpen] = React.useState(false)
  const [groupOverview, setGroupOverview] = React.useState(true)
  const [selected, setSelected] = React.useState<ReplayRow | null>(null)
  const [refreshToken, setRefreshToken] = React.useState(0)
  const sortingState = React.useSyncExternalStore(subscribe, getStore)
  const [sortingSyncBusy, setSortingSyncBusy] = React.useState(false)
  const [sortingError, setSortingError] = React.useState('')
  const sortSequence = React.useRef(0)
  const replay = useRoutingReplay(true, mode === 'config' ? '' : undefined)
  const refreshRouting = React.useCallback(() => { replay.invalidateWorkspace(); replay.refresh() }, [replay.invalidateWorkspace, replay.refresh])
  const editor = useRoutingEditor(refreshRouting)
  const groups = useRouteGroups(refreshRouting, () => { void editor.load('') })
  const accountControl = useRoutingAccounts(editor, replay.suspendWorkspace, replay.resumeWorkspace)
  const pageEditor = { ...editor, busy: editor.busy || accountControl.busy || sortingState.sortBusy || sortingSyncBusy }
  const busyRef = React.useRef(pageEditor.busy)
  busyRef.current = pageEditor.busy
  const dirtyCount = editor.dirtyCount + groups.dirtyCount
  const [modal, setModal] = React.useState<
    | { kind: 'sticky' | 'health' }
    | { kind: 'account' | 'sort'; id: string }
    | { kind: 'protection'; workspace: RoutingWorkspace }
    | { kind: 'create' }
    | null
  >(null)
  const workspace = editor.draft?.workspace || replay.workspace
  const creationWorkspace = replay.workspace && (!workspace || replay.workspace.updatedAt >= workspace.updatedAt) ? replay.workspace : workspace
  const sortSnapshot = replay.workspace?.sorting && (!workspace?.sorting || replay.workspace.sorting.updatedAt > workspace.sorting.updatedAt)
    ? replay.workspace.sorting : workspace?.sorting
  const sorting = sortingState.sorting && (!sortSnapshot || sortingState.sorting.updatedAt > sortSnapshot.updatedAt) ? sortingState.sorting : sortSnapshot
  const profile = editor.draft?.mode === 'inherit' ? workspace?.inheritedProfile : editor.draft?.profile
  const strategy = groups.draft?.group.strategy || profile?.strategy || workspace?.globalSettings?.routingStrategy || workspace?.settings.routingStrategy
  const sticky = groups.draft?.group.sticky || profile?.sticky || workspace?.globalSettings?.routingSticky || workspace?.settings.routingSticky
  const scopeModel = groups.draft?.group.model || editor.scope

  const refreshParallelSummary = React.useCallback(async () => {
    try {
      const next = await routingParallelApi.load()
      setParallelView(next)
    } catch { /* 下次打开并发面板时重试 */ }
  }, [])
  React.useEffect(() => { void editor.load('') }, [editor.load])
  React.useEffect(() => { void refreshParallelSummary() }, [refreshParallelSummary])
  React.useEffect(() => {
    const sync = (event: Event) => {
      const detail = (event as CustomEvent<ParallelPolicyView | undefined>).detail
      if (detail && typeof detail === 'object' && 'settings' in detail && Array.isArray(detail.targets)) {
        setParallelView(detail)
        return
      }
      void refreshParallelSummary()
    }
    window.addEventListener(PARALLEL_POLICY_CHANGED, sync)
    return () => window.removeEventListener(PARALLEL_POLICY_CHANGED, sync)
  }, [refreshParallelSummary])
  React.useEffect(() => { if (sortSnapshot) adoptAccountSorting(sortSnapshot) }, [sortSnapshot])
  React.useEffect(() => {
    if (!replay.workspace || accountControl.busy || editor.busy || sortingState.sortBusy || sortingSyncBusy) return
    editor.syncAccounts(replay.workspace.accounts, replay.workspace.updatedAt)
    editor.syncWorkspace(replay.workspace)
    editor.syncSorting(replay.workspace.sorting)
  }, [replay.workspace, accountControl.busy, editor.busy, sortingState.sortBusy, sortingSyncBusy, editor.syncAccounts, editor.syncWorkspace, editor.syncSorting])
  const reloadSorting = React.useCallback(async () => {
    const id = ++sortSequence.current
    busyRef.current = true
    replay.invalidateWorkspace()
    setSortingSyncBusy(true); setSortingError('')
    try {
      const next = await bridge().getRoutingWorkspace()
      if (id !== sortSequence.current) return
      editor.syncAccounts(next.accounts, next.updatedAt)
      editor.syncWorkspace(next)
      editor.syncSorting(next.sorting)
      adoptAccountSorting(next.sorting)
    } catch (failure) {
      if (id === sortSequence.current) setSortingError(t('消耗规则已保存，但路由列表刷新失败：{error}', { error: errorMessage(failure) }))
    } finally {
      if (id === sortSequence.current) { setSortingSyncBusy(false); refreshRouting() }
    }
  }, [editor.syncAccounts, editor.syncWorkspace, editor.syncSorting, replay.invalidateWorkspace, refreshRouting])
  React.useEffect(() => {
    const changed = (event: Event) => {
      const next = (event as CustomEvent<AccountSorting>).detail
      if (!next?.rules || !next.accountOrder) return
      void reloadSorting()
    }
    window.addEventListener('wb:account-sorting', changed)
    return () => { sortSequence.current++; window.removeEventListener('wb:account-sorting', changed) }
  }, [reloadSorting])
  React.useEffect(() => {
    if (mode !== 'replay' || !selected || !isTraceRunning(selected)) return
    let alive = true
    let pending = false
    const timer = window.setInterval(async () => {
      if (pending || document.hidden || host().wbApp?.currentPage !== 'routing') return
      pending = true
      try {
        const next = await bridge().getRoutingTraceRequest({ id: selected.id, ts: selected.ts })
        if (alive) setSelected(current => current && requestKey(current) === requestKey(next) ? next : current)
      } catch { /* 下个周期再试 */ }
      finally { pending = false }
    }, 2500)
    return () => { alive = false; window.clearInterval(timer) }
  }, [mode, selected?.id, selected?.ts, selected && isTraceRunning(selected)])

  const openRequest = (row: ReplayRow) => { setSelected(row); setMode('replay') }
  const openScope = (model: string) => {
    if (busyRef.current || groups.busy) return
    const group = Object.values(groups.drafts).find(draft => draft.group.model.toLowerCase() === model.toLowerCase())
    groups.select(group?.group.id || '')
    setGroupOverview(false)
    if (!group) void editor.load('')
  }
  const openConfig = (model: string) => { setMode('config'); openScope(model) }
  const refreshReplay = async () => {
    replay.refresh()
    setRefreshToken(value => value + 1)
    if (!selected) return
    try {
      const next = await bridge().getRoutingTraceRequest({ id: selected.id, ts: selected.ts })
      setSelected(current => current && requestKey(current) === requestKey(next) ? next : current)
    } catch { /* 列表下次刷新会带回新状态 */ }
  }
  const close = () => { setModal(null); refreshRouting() }
  const reloadConfig = async () => {
    replay.refresh()
    if (groupOverview) { await groups.load(); return }
    if (groups.selected) { await groups.reload(); return }
    void groups.load()
    if (editor.draft && draftDirty(editor.draft)
      && !await confirmDialog(t('重新读取会丢弃当前范围的未保存草稿，其他范围的草稿保留。'), { title: t('重新读取配置'), confirmText: t('重新读取') })) return
    void editor.load(editor.scope, true)
  }
  React.useEffect(() => {
    requestTrace = row => { if (row) setSelected({ ...row }); setMode('replay') }
    refreshWorkspace = () => { replay.refresh(); void groups.load() }
    return () => { requestTrace = undefined; refreshWorkspace = undefined }
  }, [replay.refresh, groups.load])

  const reserved = Object.values(groups.drafts).map(draft => draft.group)
  const rail = <RoutingRail editor={pageEditor} groups={groups} workspace={workspace} onModel={openScope} onGroup={id => { if (!busyRef.current) { groups.select(id); setGroupOverview(false) } }}
    onAdd={() => setModal({ kind: 'create' })} />
  const accountSettings = (id: string) => {
    if (busyRef.current) return
    setModal({ kind: 'account', id })
  }
  const groupSettings = (id: string) => {
    if (busyRef.current || groups.busy) return
    if (sorting) adoptAccountSorting(sorting)
    setModal({ kind: 'sort', id })
  }

  const saveParallelTarget = async (targetId: string, enabled: boolean, override: ParallelOverride | null) => {
    const current = parallelView || await routingParallelApi.load()
    const next = await routingParallelApi.save({ settings: withTargetOverride(current.settings, targetId, enabled, override), revision: current.revision })
    setParallelView(next)
  }
  return <>
    {parallelOpen ? <Dialog open onOpenChange={open => { if (!open) setParallelOpen(false) }}>
      <DialogContent><DialogHeader><DialogTitle>{t('并发请求')}</DialogTitle></DialogHeader><DialogBody>
        <RoutingParallelPanel api={routingParallelApi} t={t} active initialView={parallelView} onSaved={setParallelView} />
      </DialogBody></DialogContent></Dialog> : null}
    <div className='routing-page-bar routing-workbench-bar'>
      <SegmentedControl aria-label={t('路由模式')} value={mode} onValueChange={setMode} options={[
        { value: 'config', label: <><RouteIcon name='route' />{t('路由配置')}{dirtyCount ? <Badge variant='warning' shape='tag'>{dirtyCount}</Badge> : null}</> },
        { value: 'replay', label: <><RouteIcon name='requests' />{t('请求回放')}</> },
        { value: 'upstream', label: t('特殊请求与错误处理') },
      ]} />
      <span className='routing-page-policy'>{mode === 'config'
        ? workspace && !groupOverview ? `${groups.draft && strategy === 'provider' ? t('成员内轮询') : strategyLabel(strategy)} · ${t('粘滞 {mode}', { mode: stickyLabel(sticky) })}` : ''
        : t('历史只读，不影响当前配置')}</span>
      <div className='routing-page-actions flex-wrap'>
        {mode === 'config' ? <><TitleRouteSettings /><VisionAssistSettings api={callJson} /></> : null}
        {mode === 'config' ? <div className='routing-overview-tabs'><Button variant='ghost' size='sm' data-active={groupOverview ? '' : undefined} aria-pressed={groupOverview} onClick={() => { setGroupOverview(true); void groups.load() }}>{t('路由组概览')}</Button>
          <Button variant='ghost' size='sm' data-active={!groupOverview ? '' : undefined} aria-pressed={!groupOverview} onClick={() => openScope('')}>{t('全局网关设置')}</Button></div> : null}
        {mode === 'replay' ? <Button variant='ghost' size='sm' onClick={() => host().wbApp?.showPage('requests')}><RouteIcon name='requests' />{t('请求日志')}</Button> : null}
        <Button variant='ghost' size='sm' onClick={() => setParallelOpen(true)}>{t('并发请求')}</Button>
        <Button variant='ghost' size='sm' onClick={() => setModal({ kind: 'sticky' })}><RouteIcon name='lock' />{t('会话粘滞')}</Button>
        <Button variant='ghost' size='sm' onClick={() => setModal({ kind: 'health' })}><RouteIcon name='lock' />{t('渠道冻结')}</Button>
        {mode === 'replay'
          ? <Button variant='ghost' size='sm' disabled={replay.loading} onClick={() => void refreshReplay()}><RouteIcon name='refresh' />{t('刷新')}</Button>
          : <Button variant='ghost' size='sm' disabled={editor.loading || pageEditor.busy || groups.loading || groups.busy} onClick={() => void reloadConfig()}><RouteIcon name='refresh' />{t('重新读取')}</Button>}

      </div>
    </div>

    {replay.error && mode === 'replay' ? <div className='routing-page-error' role='alert'>
      <RouteIcon name='info' /><span>{replay.error}</span><Button variant='ghost' size='sm' onClick={replay.refresh}>{t('重试')}</Button>
    </div> : null}

    {mode === 'upstream' ? <RoutingUpstreamPanel /> : mode === 'config' ? <div className='routing-config-view'>
      {editor.error && !editor.draft ? <div className='routing-page-error' role='alert'>
        <RouteIcon name='info' /><span>{editor.error}</span><Button variant='ghost' size='sm' onClick={() => void editor.load(editor.scope, true)}>{t('重新读取')}</Button>
      </div> : null}
      {sortingError ? <div className='routing-page-error' role='alert'><RouteIcon name='info' /><span>{sortingError}</span>
        <Button variant='ghost' size='sm' disabled={sortingSyncBusy} onClick={() => void reloadSorting()}>{t('重试')}</Button></div> : null}
      {groupOverview ? <RoutingGroupsDashboard editor={groups} onOpen={id => { groups.select(id); setGroupOverview(false) }} onCreate={() => setModal({ kind: 'create' })} /> : <div className='routing-config-shell'>
        {rail}
        {groups.selected ? <RoutingGroupPanel key={groups.selected} editor={groups} accounts={replay.workspace?.accounts || workspace?.accounts || []}
          reserved={reserved} baseUrl={host().wbPortPanel?.gatewayBase() || `http://127.0.0.1:${workspace?.gateway.port || 3065}`}
          onAccount={accountSettings} sorting={sorting} now={replay.now} onSort={groupSettings} parallelSettings={parallelView?.settings} onOpenParallel={() => setParallelOpen(true)} onSaveParallel={saveParallelTarget} /> :
          <RoutingConfigPanel key={editor.scope} editor={pageEditor} scope={editor.scope} now={replay.now} accountControl={accountControl} onScope={openScope}
            onAccount={accountSettings} onSort={groupSettings}
            onProtection={workspace => setModal({ kind: 'protection', workspace })} parallelSettings={parallelView?.settings} onOpenParallel={() => setParallelOpen(true)} onSaveParallel={saveParallelTarget} />}
      </div>}
    </div> : <div className='routing-replay-layout'>
      <aside className='routing-request-rail'>
        <RoutingRequestList active query={replay.query} selectedKey={selected ? requestKey(selected) : ''} refreshToken={refreshToken}
          onOpenRequest={openRequest} onModel={replay.selectModel} onMinutes={replay.setMinutes} onScope={replay.setScope} onSearch={replay.setSearch} />
      </aside>
      <section className='routing-replay-main'>
        {selected ? <RoutingExecTimeline key={requestKey(selected)} row={selected} now={replay.now}
          onDetail={row => host().wbRequestDetail?.open(row.id, row)} onConfig={openConfig} />
          : <Empty>{replay.loading ? <Spinner /> : t('选择左侧请求查看选路过程')}</Empty>}
      </section>
    </div>}

    {modal?.kind === 'create' && creationWorkspace && groups.data ? <RoutingCreateDialog choices={groups.data.catalog}
      accounts={creationWorkspace.accounts} reserved={reserved}
      disabled={pageEditor.busy || editor.loading || groups.busy || groups.loading} onClose={() => setModal(null)}
      onCreateGroup={group => { const created = groups.create(group); if (created) setGroupOverview(false); return created }} /> : null}
    {modal?.kind === 'sticky' ? <RoutingStickyDialog model={mode === 'config' ? scopeModel : replay.model} onClose={close} /> : null}
    {modal?.kind === 'health' ? <RoutingHealthDialog model={mode === 'config' ? groupOverview ? undefined : scopeModel : replay.model} onClose={close} /> : null}
    {modal?.kind === 'protection' ? <RoutingSettingsDialog protectionOnly workspace={modal.workspace} onClose={close} /> : null}
    {modal?.kind === 'sort' ? <GroupSettingsDialog key={modal.id} provider={modal.id} onClose={close}
      accounts={workspace?.accounts} sorting={sorting}
      routeContext={groups.selected || editor.scope && editor.draft?.mode !== 'inherit'
        ? <p className='routing-config-note'>{t('这里调整的是账号组的全局消耗规则；当前路由组的账号顺序保持不变。')}</p> : undefined} /> : null}
    {modal?.kind === 'account' ? <AccountSettingsDialog key={modal.id} id={modal.id} initialAccount={replay.workspace?.accounts.find(account => account.id === modal.id) || workspace?.accounts.find(account => account.id === modal.id)} onClose={close}
      routeContext={<p className='routing-config-note'>{t('账号设置与所有路由共用，不改变当前路由的参与名单。')}</p>} /> : null}
  </>
}

const selector = '.page[data-page="routing"]'
function mount() {
  const section = document.querySelector<HTMLElement>(selector)
  if (!section || section.dataset.routingMounted === '1') return
  section.dataset.routingMounted = '1'
  createRoot(section).render(<IslandErrorBoundary mode="page" scope="RoutingPage"><RoutingPage /></IslandErrorBoundary>)
}
declare global { interface Window { wbRoutingPanel?: { load(): Promise<void>; openReplay(row?: ReplayRow | null): Promise<void> } } }
window.wbRoutingPanel = {
  async load() { refreshWorkspace?.() },
  async openReplay(row) { host().wbRequestDetail?.close?.(); host().wbApp?.showPage('routing'); requestTrace?.(row) },
}
mountOnPage('routing', selector, mount)
