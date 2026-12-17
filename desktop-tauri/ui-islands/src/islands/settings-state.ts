/**
 * Agent2API · 设置页的状态与流程层聚合入口。
 *
 * 具体职责按领域拆至 ./settings-state/* 子模块，本文件汇总并行 load() 并对外
 * 保持 100% 兼容导出，所有既有调用方无需改动导入路径。
 */

import { loadPricingSettings } from './model-pricing'
import { shared } from './settings-model'
import { loadAccount, loadLanExtras, loadSettings } from './settings-state/settings-app-lan'
import { beginSettingsBootstrap } from './settings-state/settings-bootstrap'
import { loadRetention, loadStorage, reconnectDbRestore } from './settings-state/settings-data-backup'
import {
  loadCors,
  loadClineHeaders,
  loadDebug,
  loadDeveloperRoleCompat,
  loadModelsDev,
  loadPrivacy,
  loadReasoningCollapse,
  loadSanitize,
} from './settings-state/settings-gateway-features'
import {
  loadImageCompress,
  loadQueue,
  loadStreamKeepalive,
  loadTimeouts,
} from './settings-state/settings-gateway-numeric'
import { getSnapshot, publish, registerCategoryLoadHandler, registerLoadHandler, renderUnits, restoreCategory, showCategory } from './settings-state/settings-store'
import { readPanelLogin } from './settings-state/settings-types'

export * from './settings-state/settings-types'
export {
  applyUnits,
  getSnapshot,
  panelLogout,
  renderUnits,
  restoreCategory,
  selectCategory,
  showCategory,
  subscribe,
  useSettings,
} from './settings-state/settings-store'
export * from './settings-state/settings-app-lan'
export * from './settings-state/settings-data-backup'
export * from './settings-state/settings-gateway-numeric'
export * from './settings-state/settings-gateway-features'
export * from './settings-state/settings-prompt-state'

/* ─── 加载入口 ─────────────────────────────── */

let inflightLoad: Promise<void> | null = null

/**
 * 设置页数据入口（app.js 切入该页时调用，upgrade-panel 迁移完成后也调）。
 * 优先走单次聚合 bootstrap 请求，再分发到各子状态，避免入页时并发 25+ 条小请求；
 * 若遇到旧版服务端不支持 bootstrap，则自动回退逐项加载。
 */
let settingsOpened = false
const categoryLoads = new Map<string, Promise<void>>()
const loadedCategories = new Set<string>()

function loadCategory(category: string, checkUpdate = false): Promise<void> {
  const pending = categoryLoads.get(category)
  if (pending) return pending
  if (loadedCategories.has(category) && category !== 'system' && category !== 'about') return Promise.resolve()
  const tasks: Record<string, (() => unknown)[]> = {
    account: [loadAccount],
    general: [loadSettings, () => loadPricingSettings().catch(() => null)],
    gateway: [loadSettings, loadLanExtras, loadQueue, loadImageCompress, loadTimeouts, loadStreamKeepalive,
      loadDeveloperRoleCompat, loadReasoningCollapse, loadClineHeaders, loadModelsDev, loadSanitize, loadDebug],
    timeout: [loadTimeouts, loadStreamKeepalive],
    security: [loadCors, loadPrivacy],
    data: [loadRetention, loadStorage, reconnectDbRestore],
    system: [() => shared().wbSystemInfoPane?.load?.()],
    about: [() => checkUpdate ? shared().wbUpdatePanel?.check?.() : shared().wbUpdatePanel?.load?.(),
      () => window.wbServerConnection && (checkUpdate ? shared().wbClientUpdatePanel?.check?.() : shared().wbClientUpdatePanel?.load?.())],
  }
  const task = Promise.resolve().then(async () => {
    await Promise.all((tasks[category] || []).map(run => run()))
    loadedCategories.add(category)
  }).finally(() => { categoryLoads.delete(category) })
  categoryLoads.set(category, task)
  return task
}

export async function load({ checkUpdate = false }: { checkUpdate?: boolean } = {}): Promise<void> {
  if (inflightLoad) {
    if (checkUpdate) {
      showCategory('about')
      await shared().wbUpdatePanel?.check?.()
    }
    return inflightLoad
  }
  settingsOpened = false
  loadedCategories.clear()
  if (checkUpdate) showCategory('about')
  else restoreCategory()
  settingsOpened = true
  const task = (async () => {
    renderUnits()
    publish({ panelLogin: readPanelLogin() })
    window.dispatchEvent(new Event('wb:settings-load'))
    const category = getSnapshot().category
    if (category !== 'system' && category !== 'about') await beginSettingsBootstrap()
    await loadCategory(category, checkUpdate)
  })().finally(() => {
    if (inflightLoad === task) inflightLoad = null
  })
  inflightLoad = task
  return task
}

registerLoadHandler(() => load())
registerCategoryLoadHandler(category => {
  if (settingsOpened) void loadCategory(category)
})
