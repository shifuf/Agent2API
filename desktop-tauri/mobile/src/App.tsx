import { useEffect } from 'react'
import { store, useStore } from './core/store'
import { ConnectionBanner } from './ui/ConnectionBanner'
import { NavigationDock, ToastHost } from './ui/components'
import { AccountDetailSheet } from './views/AccountSheets'
import { AddAccountSheet } from './views/CheckinAndAddSheets'
import { AccountsView } from './views/AccountsView'
import { AuthGateView, ServerSetupView } from './views/AuthView'
import { ChatView } from './views/ChatView'
import { CheckinView } from './views/CheckinView'
import { DashboardView } from './views/DashboardView'
import { KeyEditorSheet, ModelMappingSheet, ModelTestSheet } from './views/ForwardingSheets'
import { KeysView } from './views/KeysView'
import { ModelsView } from './views/ModelsView'
import { NavCustomizerSheet } from './views/NavCustomizerSheet'
import { RoutingView } from './views/RoutingView'
import { ScheduledView } from './views/ScheduledView'
import {
  ForwardingConfigSheet,
  LogsSheet,
  PasswordSheet,
  RequestsSheet,
  ServersSheet,
} from './views/SettingsSheets'
import { NotificationSheet } from './views/NotificationSheet'
import { OauthSheet } from './views/OauthSheet'
import { PricingSheet } from './views/PricingSheet'
import { UsageScheduleSheet } from './views/UsageScheduleSheet'
import { SettingsView } from './views/SettingsView'
import { CloudSyncView, DocsView, PluginsView, ProxiesView, ReportView, RequestsView, ToolsView } from './views/ForkViews'
import { mobileBrand } from './lib/panel-branding'
import { useBrandDocument, useBranding } from '../../ui-shared/panel-branding'
import { MobileClaimVerificationNotice } from './views/MobileClaimVerificationNotice'

function ActiveSheetHost() {
  const { sheet } = useStore()
  if (!sheet) return null
  const close = () => store.closeSheet()

  switch (sheet.kind) {
    case 'servers':
      return <ServersSheet onClose={close} />
    case 'nav-customizer':
      return <NavCustomizerSheet onClose={close} />
    case 'add-account':
      return <AddAccountSheet defaultProvider={sheet.defaultProvider} onClose={close} />
    case 'account-detail':
      return <AccountDetailSheet account={sheet.account} onClose={close} />
    case 'model-test':
      return <ModelTestSheet model={sheet.model} onClose={close} />
    case 'model-mappings':
      return <ModelMappingSheet onClose={close} />
    case 'key-editor':
      return <KeyEditorSheet item={sheet.item} onClose={close} />
    case 'requests':
      return <RequestsSheet onClose={close} />
    case 'logs':
      return <LogsSheet onClose={close} />
    case 'forwarding-config':
      return <ForwardingConfigSheet onClose={close} />
    case 'usage-schedule':
      return <UsageScheduleSheet onClose={close} />
    case 'password':
      return <PasswordSheet onClose={close} />
    case 'notifications':
      return <NotificationSheet onClose={close} />
    case 'oauth':
      return <OauthSheet onClose={close} />
    case 'pricing':
      return (
        <PricingSheet
          initialProvider={sheet.provider}
          initialModel={sheet.model}
          initialPricing={sheet.pricing}
          onClose={close}
        />
      )
    default:
      return null
  }
}

export function App() {
  const brand = useBranding(mobileBrand)
  useBrandDocument(brand.displayName, brand.logoUrl)
  const { tab, packaged, server, authLost } = useStore()
  const goToLogin = !packaged && authLost === 'login'

  useEffect(() => {
    if (goToLogin) window.location.replace('/shifufadmin?next=%2Fm')
  }, [goToLogin])

  useEffect(() => {
    if (packaged) return
    // Cookie 被代理丢弃时，只在登录后的首次导航用此标记加载外壳。
    const url = new URL(window.location.href)
    if (url.searchParams.get('from') === 'login') {
      url.searchParams.delete('from')
      window.history.replaceState(window.history.state, '', url)
    }
  }, [packaged])

  useEffect(() => {
    if (server?.base) {
      void store.refresh(true)
    }
  }, [server?.base])

  useEffect(() => {
    const cap = (
      window as Window & {
        Capacitor?: {
          Plugins?: {
            App?: {
              addListener?: (
                eventName: string,
                cb: () => void,
              ) => Promise<{ remove: () => void }> | { remove: () => void }
            }
          }
        }
      }
    ).Capacitor

    const sub = cap?.Plugins?.App?.addListener?.('backButton', () => {
      const current = store.getState()
      if (current.sheet) {
        store.closeSheet()
      } else if (!current.navTabs.includes(current.tab)) {
        store.returnFromSubPage()
      } else if (current.tab !== 'dashboard') {
        store.setTab('dashboard')
      }
    })

    return () => {
      if (sub && typeof (sub as Promise<{ remove: () => void }>).then === 'function') {
        void (sub as Promise<{ remove: () => void }>).then(h => h.remove())
      }
    }
  }, [])

  if (packaged && !server) {
    return (
      <>
        <ServerSetupView />
        <ActiveSheetHost />
        <ToastHost />
      </>
    )
  }

  if (goToLogin) return null
  if (authLost) {
    return (
      <>
        <AuthGateView mode={authLost} />
        <ConnectionBanner />
        <ActiveSheetHost />
        <ToastHost />
      </>
    )
  }

  return (
    <>
      {tab === 'dashboard' ? <DashboardView /> : null}
      {tab === 'checkin' ? <CheckinView /> : null}
      {tab === 'scheduled' ? <ScheduledView /> : null}
      {tab === 'accounts' ? <AccountsView /> : null}
      {tab === 'models' ? <ModelsView /> : null}
      {tab === 'routing' ? <RoutingView /> : null}
      {tab === 'keys' ? <KeysView /> : null}
      {tab === 'chat' ? <ChatView /> : null}
      {tab === 'settings' ? <SettingsView /> : null}
      {tab === 'plugins' ? <PluginsView /> : null}
      {tab === 'proxies' ? <ProxiesView /> : null}
      {tab === 'cloud-sync' ? <CloudSyncView /> : null}
      {tab === 'tools' ? <ToolsView /> : null}
      {tab === 'docs' ? <DocsView /> : null}
      {tab === 'report' ? <ReportView /> : null}
      {tab === 'requests' ? <RequestsView /> : null}
      <ConnectionBanner />
      <MobileClaimVerificationNotice />
      <NavigationDock />
      <ActiveSheetHost />
      <ToastHost />
    </>
  )
}
