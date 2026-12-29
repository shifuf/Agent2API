/**
 * Agent2API · 「添加账号」弹窗：自定义提供商（新建 / 加入已有）。
 *
 * 替换旧 ui/add-custom-provider.js。自定义提供商（custom- 前缀，运行期数据）的
 * 添加方式有两种：新建提供商 + 首个账号（POST /api/custom-providers）、往已有
 * 提供商再加账号（POST /api/accounts）—— 字段与端点都成对出现，与内置家那份
 * 「一份字段配置 + 统一提交」的模型对不上，因此单独一块。
 *
 * ── 两种添加方式怎么选 ────────────────────────────────────
 * **不由块内问**。第 1 步点的是「新建自定义提供商」那张卡还是一家已有提供商的
 * 卡片，本身就已经回答了「给谁加账号」：前者上下文里没有 id → 新建，后者带着
 * 那家的 id → 加入已有并预选它。要改主意关掉表单弹窗回列表重选（第 1 步还在
 * 下面开着）。于是这里只剩「按上下文落到哪种模式」，没有模式切换控件。
 *
 * ── 主按钮为什么在底部操作条 ──────────────────────────────
 * 留在字段流里它会和输入框同一个节奏、主次不分，底部条同时给失败提示一个固定
 * 位置（toast 几秒后就没了）。因此拆成两个组件：表单段（这里）与底部操作条
 * （CustomFootActions），两者只通过 DOM id 与 mode 沟通 —— 提交读的就是
 * 输入框当前值，与旧实现一致。
 */

import * as React from 'react'
import {
  Button,
  Checkbox,
  DialogSection,
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
  Field,
  FieldDescription,
  FieldLabel,
  Input,
  Label,
} from '@ui'

import {
  clearFields,
  describeError,
  draftProps,
  readField,
  setDraftValue,
  shared,
  toast,
  type CustomProviderRecord,
} from './add-account-bridge'
import { balanceSpecOf, type BalanceFieldKey } from './balance-query'
import { AccountSettingsIcon, SettingGroup } from './accounts-settings-fields'
import { CustomProviderPayloadFields } from './custom-provider-advanced-fields'
import {
  headersRecordToRows,
  normalizeImagesEditStyle,
  parseExtraBodyDraft,
  parseHeaderRows,
  type CustomHeaderRow,
  type ExtraBodyMode,
  type ImagesEditStyle,
} from '../../../ui-shared/custom-provider-payload'
import { customProtocolLabel, previewCustomEndpointUrl } from './models-custom-source'
import { DuplicateProviderDialog } from './add-provider-duplicate-dialog'
import { presetOfProvider, sameProviderEndpoint } from './add-provider-metadata'
import { t } from '../i18n'
import { ChannelKeyGroups, ChannelKeyGroupsDialog, clearChannelGroups, readChannelGroups, channelGroupsPayload, type KeyGroupDraft } from './channel-key-groups'
import { ChannelProtocolFields } from './channel-protocol-fields'

/** 展示名长度上限（与后端 custom_providers::MAX_NAME_CHARS 一致，前端先挡一次） */
const MAX_NAME_CHARS = 64
/** 账号备注名长度上限（与 add-provider-forms 的 MAX_NAME_LENGTH 同一口径） */
const MAX_ACCOUNT_NAME_CHARS = 100

/** Base URL 的填法：Anthropic / Gemini 走根地址，OpenAI 兼容要带 /v1（后端按协议拼路径） */
const BASE_HINT_OPENAI = t('OpenAI 兼容填到 /v1；无需追加 /chat/completions、/responses、/embeddings、/rerank、/decisions 或 /systemone')
const BASE_HINT_ANTHROPIC = t('Anthropic 协议填根地址（无需追加 /v1/messages）')
const BASE_HINT_GEMINI = t('Gemini 协议填根地址（无需追加 /v1beta/models）')
const BASE_PLACEHOLDER_OPENAI = 'https://open.bigmodel.cn/api/paas/v4'
const BASE_PLACEHOLDER_ANTHROPIC = 'https://api.anthropic.com'
const BASE_PLACEHOLDER_GEMINI = 'https://generativelanguage.googleapis.com'

/** 协议下拉的兜底选项：值必须与后端 PROTOCOLS 逐字一致（选项定义收在 providers.js） */
const FALLBACK_PROTOCOLS = [
  { value: 'chat_completions', label: 'OpenAI - Chat Completions' },
  { value: 'responses', label: 'OpenAI - Responses' },
  { value: 'anthropic', label: 'Anthropic - Messages' },
  { value: 'gemini', label: 'Google - Gemini' },
  { value: 'images', label: 'OpenAI - Images (/images/generations)' },
  { value: 'embeddings', label: 'OpenAI - Embeddings' },
  { value: 'rerank', label: 'Rerank (/rerank)' },
  { value: 'decisions', label: 'OpenAI - Decisions (/decisions)' },
  { value: 'systemone', label: 'System One (/systemone)' },
]

const PROTOCOL_ID = 'custom-protocol-select'
const AUTO_DETECT_PROTOCOL_ID = 'custom-auto-detect-protocol'
const NAME_ID = 'custom-name-input'
const BASEURL_ID = 'custom-baseurl-input'
const APIKEY_ID = 'custom-apikey-input'
const NOAUTH_ID = 'custom-noauth-check'
const EXISTING_APIKEY_ID = 'custom-existing-apikey-input'
const EXISTING_NOAUTH_ID = 'custom-existing-noauth-check'
const EXISTING_NAME_ID = 'custom-existing-name-input'

export const CREATE_BUTTON_ID = 'custom-create-button'
export const EXISTING_BUTTON_ID = 'custom-existing-button'
export const REMOVE_BUTTON_ID = 'custom-existing-remove'

/** 提交互斥锁：弹窗内的提交不占用账号列表的 busy 锁（与内置家的 addBusy 同一取向） */
let submitBusy = false
let activeCreatePreset: string | undefined
const createFieldDrafts = new Map<string, { name: string; baseUrl: string; protocol: string; autoDetectProtocol: boolean; noAuth: boolean }>()
const createDraftId = (presetKey: string) => `create-channel:${presetKey || 'custom'}`

/** 新建自定义提供商的请求头/请求体草稿（供 CustomProviderBlock 与底部 CustomFootActions 同步读取） */
let createPayloadDraft: {
  headers: CustomHeaderRow[]
  extraBodyText: string
  extraBodyMode: ExtraBodyMode
  imagesEditStyle: ImagesEditStyle
} = {
  headers: [],
  extraBodyText: '',
  extraBodyMode: 'default',
  imagesEditStyle: 'multipart',
}

function resetCreatePayloadDraft(
  headers: CustomHeaderRow[] = [],
  imagesEditStyle: ImagesEditStyle = 'multipart',
): void {
  createPayloadDraft = {
    headers,
    extraBodyText: '',
    extraBodyMode: 'default',
    imagesEditStyle,
  }
}

const protocolOptions = (): Array<{ value: string; label: string }> =>
  shared().wbProviders?.PROTOCOL_OPTIONS || FALLBACK_PROTOCOLS

const customList = (): CustomProviderRecord[] => shared().wbProviders?.customList?.() || []

/* ─── 余额查询方案那一段（预置卡带来方案时才出现）─────────
 *
 * 方案与字段说明见 `balance-query.tsx`；这里只负责「按方案渲染输入框」与
 * 「提交时读出来」。两家（新建 / 加入已有）各有一份字段，DOM id 前缀因此分开。
 */

const BALANCE_CREATE_PREFIX = 'custom-balance'
const BALANCE_EXISTING_PREFIX = 'custom-existing-balance'

/** 方案字段的 DOM id（与草稿读写、提交读取三处共用同一个拼法） */
const balanceFieldId = (prefix: string, key: BalanceFieldKey): string => `${prefix}-${key}-input`

/** 预置卡声明的方案（空串 = 这个预置没有余额方案） */
function presetSchemeOf(presetKey: string): string {
  if (!presetKey) return ''
  const preset = shared().wbPresetProviders?.presetOf?.(presetKey)
  return String(preset?.balance?.scheme || '')
}

/**
 * 读余额查询字段 → 请求体里的 `balanceQuery`（只带**非空**字段）。
 *
 * 语义与后端 `custom_accounts::normalize_balance_query_patch` 一致：缺省 = 不写、
 * 空串 = 不修改。新增账号这一刻没有「已配置」可言，留空就是「不配」，整个键
 * 不提交即可；方案没有字段的四家（Sub2API / DeepSeek / OpenCode Go / 智谱
 * 国际站）返回 null。
 */
function readBalanceQuery(scheme: string, prefix: string): Record<string, string> | null {
  const spec = balanceSpecOf(scheme)
  if (!spec || !spec.fields.length) return null
  const query: Record<string, string> = {}
  for (const field of spec.fields) {
    const value = readField(balanceFieldId(prefix, field.key))
    if (value) query[field.key] = value
  }
  return Object.keys(query).length ? query : null
}

/** 清空余额查询字段（提交成功后复位，下次进来是干净的） */
function clearBalanceFields(scheme: string, prefix: string): void {
  const spec = balanceSpecOf(scheme)
  if (!spec) return
  for (const field of spec.fields) setDraftValue(balanceFieldId(prefix, field.key), '')
}

/**
 * 余额查询那一段（**只有带方案的家渲染**）。
 *
 * 非受控 + 草稿：与这份表单的其它字段同一手法（提交动作在底部操作条那个组件
 * 里，按 DOM id 现读，见文件头）。方案没有字段时**不渲染输入框**，只留一句
 * 方案说明 —— 用户仍要看得见「这一家拿什么查余额」（DeepSeek 那类「不用额外
 * 填东西」的家，这一行就是全部）。
 */
function BalanceFields({ scheme, prefix }: { scheme: string; prefix: string }): React.ReactElement | null {
  const spec = balanceSpecOf(scheme)
  if (!spec) return null
  return (
    <>
      <div className='add-field'>
        <Label>{t('余额查询')}</Label>
        <div className='col-start-2 row-start-1 flex h-[30px] items-center'>
          <span className='text-xs text-subtle'>{t('方案：{label}', { label: spec.label })}</span>
          <span className='ml-1.5 text-xs text-subtle'>{spec.endpoint}</span>
        </div>
        <span className='hint'>{spec.note}</span>
      </div>
      {spec.fields.map(field => (
        <div className='add-field' key={field.key}>
          <Label htmlFor={balanceFieldId(prefix, field.key)}>{field.label}</Label>
          <Input
            id={balanceFieldId(prefix, field.key)}
            type={field.secret ? 'password' : 'text'}
            autoComplete={field.secret ? 'new-password' : 'off'}
            placeholder={field.placeholder}
            {...draftProps(balanceFieldId(prefix, field.key))}
          />
          <span className='hint'>{field.hint}</span>
        </div>
      ))}
    </>
  )
}

/** 提交按钮的忙态包装（与内置家的 runAdd 同一形制；锁是模块级的，弹窗内互斥） */
async function runSubmit(setBusy: (value: boolean) => void, task: () => Promise<void>): Promise<void> {
  if (submitBusy) return
  submitBusy = true
  setBusy(true)
  try {
    await task()
  } finally {
    submitBusy = false
    setBusy(false)
  }
}

/** 添加成功后的统一收尾：关弹窗、刷新自定义目录与账号列表、提示 */
async function afterCustomAdd(message: string): Promise<void> {
  // 两层一起关（表单弹窗 + 下面的列表弹窗）：只摘外层会让表单留在屏幕上
  shared().wbAddAccountModal?.close?.()
  // 目录先刷：账号行 / 筛选器显示的提供商名都来自 wbProviders 的缓存
  await shared().wbProviders?.refreshCustom?.()
  await shared().wbApp?.refresh?.()
  toast(message)
}

/* ─── 「该上游无需鉴权」勾选框 ─────────────── */

/**
 * 勾选框的状态由 React 持有（组件库的 Checkbox 不是原生 input，`readField`
 * 那套 DOM 读法对它无效），同时写一份到表单草稿 —— 提交动作在**另一个组件**
 * （CustomFootActions）里，它与表单段之间只有「DOM id + 草稿」这一条通道
 * （与协议下拉同一手法，见文件头）。草稿里存 '1' / 空串，读侧 `readField`
 * 对非 input 的 id 会回落到草稿，于是两边不必共享 React 状态。
 */
function writeNoAuthDraft(id: string, value: boolean): void {
  setDraftValue(id, value ? '1' : '')
}

function readNoAuthDraft(id: string): boolean {
  return readField(id) === '1'
}

/** 勾选框 + 说明（两处表单共用同一行结构，差异只在说明文案） */
function NoAuthCheckbox({
  checked, note, onChange,
}: {
  checked: boolean
  note: string
  onChange: (next: boolean) => void
}): React.ReactElement {
  return (
    <div className='add-field'>
      <Label>{t('鉴权')}</Label>
      {/* 组件库的 Checkbox 不是原生 input（自绘的 role=checkbox 按钮），
          用包一层 <label> 建立关联：button 是可标注元素，点文字即可切换 */}
      <div className='col-start-2 row-start-1 flex h-[30px] items-center'>
        <Label className='inline-flex cursor-pointer items-center gap-2.5'>
          <Checkbox checked={checked} aria-label={t('该上游无需鉴权')}
            onCheckedChange={next => onChange(next === true)} />
          <span className='text-xs text-subtle'>{t('该上游无需鉴权（不发送鉴权头）')}</span>
        </Label>
      </div>
      <span className='hint'>{note}</span>
    </div>
  )
}

/* ─── 表单段 ─────────────────────────────── */

export type CustomMode = 'create' | 'existing'

export function ChannelProviderSelector({ presetKey, onSelect }: { presetKey: string; onSelect: (key: string) => void }) {
  const [search, setSearch] = React.useState('')
  const presets = shared().wbPresetProviders?.list || []
  return <nav className='channel-provider-selector' aria-label={t('API 提供商')}>
    <strong className='text-sm'>{t('API 提供商')}</strong>
    <Input value={search} onChange={event => setSearch(event.target.value)} placeholder={t('搜索提供商')} aria-label={t('搜索提供商')} />
    <div className='channel-provider-options'>
      <Button variant={presetKey ? 'ghost' : 'outline'} className='channel-provider-option' data-channel-template=''
        aria-pressed={!presetKey} onClick={() => onSelect('')}>{t('自定义提供商')}</Button>
      {presets.filter(preset => preset.name.toLowerCase().includes(search.trim().toLowerCase())).map(preset => {
        const icon = shared().wbPresetProviders?.iconOf?.(preset.key)
        return <Button key={preset.key} variant={presetKey === preset.key ? 'outline' : 'ghost'}
          className='channel-provider-option' data-channel-template={preset.key} aria-pressed={presetKey === preset.key}
          onClick={() => onSelect(preset.key)}>
          {icon && <img src={icon} alt='' className='h-5 w-5 shrink-0 object-contain' />}
          <span>{preset.name}</span>
        </Button>
      })}
    </div>
  </nav>
}

const createPayloadDrafts = new Map<string, typeof createPayloadDraft>()

export function CustomProviderBlock({
  mode,
  providerHint,
  presetKey,
  showToken,
  version,
}: {
  mode: CustomMode
  /** 第 1 步点的是某一家已有提供商时的 id（空串 = 没有指定） */
  providerHint: string
  /** 第 1 步点的是预置家卡片时的 key（空串 = 不是从预置卡进来的） */
  presetKey: string
  /** 第 1 步每点一次卡就 +1；返回相同模板时保留正在编辑的草稿。 */
  showToken: number
  /** 目录刷新后的重画信号 */
  version: number
}): React.ReactElement {
  const options = protocolOptions()
  const [protocol, setProtocol] = React.useState(() => readField(PROTOCOL_ID) || options[0].value)
  const [autoDetectProtocol, setAutoDetectProtocol] = React.useState(() => readField(AUTO_DETECT_PROTOCOL_ID) === 'true')
  /** 预置家给的 Base URL 备注（用户一改协议就失效，回到按协议算的那句） */
  const [baseHintOverride, setBaseHintOverride] = React.useState('')
  /** 预置家给的 Base URL 占位提示（自建面板没有固定地址：`https://你的站点/…`） */
  const [basePlaceholderOverride, setBasePlaceholderOverride] = React.useState('')
  /** 两张表单各有一枚「该上游无需鉴权」，初值都从草稿读（关掉再打开还在） */
  const [noAuth, setNoAuth] = React.useState(() => readNoAuthDraft(NOAUTH_ID))
  const [existingNoAuth, setExistingNoAuth] = React.useState(() => readNoAuthDraft(EXISTING_NOAUTH_ID))
  const [editGroups, setEditGroups] = React.useState(false)
  const [createHeaders, setCreateHeaders] = React.useState<CustomHeaderRow[]>(() => createPayloadDraft.headers)
  const [createExtraBodyText, setCreateExtraBodyText] = React.useState(() => createPayloadDraft.extraBodyText)
  const [createExtraBodyMode, setCreateExtraBodyMode] = React.useState<ExtraBodyMode>(() => createPayloadDraft.extraBodyMode)
  const [createImagesEditStyle, setCreateImagesEditStyle] = React.useState<ImagesEditStyle>(() => createPayloadDraft.imagesEditStyle)
  const [advancedOpen, setAdvancedOpen] = React.useState(false)

  const list = React.useMemo(() => customList(), [version])
  const pickedProvider = list.find(item => item.id === providerHint)
  const current = pickedProvider?.id || ''
  const pickedName = pickedProvider?.name || t('该提供商')
  const createPreset = mode === 'create' && presetKey ? shared().wbPresetProviders?.presetOf?.(presetKey) : null
  const selfHosted = mode === 'create' && Boolean(presetKey) && !shared().wbPresetProviders?.presetOf?.(presetKey)?.baseUrl

  React.useEffect(() => {
    if (mode !== 'create') return
    const preset = presetKey ? shared().wbPresetProviders?.presetOf?.(presetKey) : undefined
    if (presetKey && !preset) return
    const presetNoAuth = preset?.account?.noAuth === true
    const restoreDraft = activeCreatePreset === presetKey
    if (!restoreDraft && activeCreatePreset !== undefined) {
      createFieldDrafts.set(activeCreatePreset, { name: readField(NAME_ID), baseUrl: readField(BASEURL_ID),
        protocol: readField(PROTOCOL_ID) || options[0].value, autoDetectProtocol: readField(AUTO_DETECT_PROTOCOL_ID) === 'true', noAuth: readNoAuthDraft(NOAUTH_ID) })
    }
    if (!restoreDraft && activeCreatePreset !== undefined) createPayloadDrafts.set(activeCreatePreset, createPayloadDraft)
    activeCreatePreset = presetKey
    if (!restoreDraft) {
      const previous = createFieldDrafts.get(presetKey)
      const defaultName = preset?.baseUrl || preset?.keepName ? preset.name : ''
      setDraftValue(NAME_ID, previous?.name ?? defaultName)
      setDraftValue(BASEURL_ID, previous?.baseUrl ?? preset?.baseUrl ?? '')
      setProtocol(previous?.protocol || preset?.protocol || options[0].value)
      setDraftValue(PROTOCOL_ID, previous?.protocol || preset?.protocol || options[0].value)
      setAutoDetectProtocol(previous?.autoDetectProtocol ?? false)
      setDraftValue(AUTO_DETECT_PROTOCOL_ID, String(previous?.autoDetectProtocol ?? false))
      setNoAuth(previous?.noAuth ?? presetNoAuth)
      writeNoAuthDraft(NOAUTH_ID, previous?.noAuth ?? presetNoAuth)
      const payload = createPayloadDrafts.get(presetKey) || { headers: headersRecordToRows(preset?.quirks?.headers), extraBodyText: '', extraBodyMode: 'default' as ExtraBodyMode, imagesEditStyle: normalizeImagesEditStyle(preset?.quirks?.imagesEditStyle) }
      createPayloadDraft = payload
      setCreateImagesEditStyle(payload.imagesEditStyle || normalizeImagesEditStyle(preset?.quirks?.imagesEditStyle))
      setCreateHeaders(payload.headers)
      setCreateExtraBodyText(payload.extraBodyText)
      setCreateExtraBodyMode(payload.extraBodyMode)
    }
    setBaseHintOverride(readField(PROTOCOL_ID) === preset?.protocol ? preset?.hint || '' : '')
    setBasePlaceholderOverride(preset?.placeholder || '')
    // showToken 仍刷新模板提示；只有切换模板或成功提交后才重置用户输入。
  }, [mode, presetKey, providerHint, showToken])

  const existingPresetKey = pickedProvider?.presetKey || ''
  React.useEffect(() => {
    if (mode !== 'existing') return
    const presetNoAuth = presetOfProvider(pickedProvider)?.account?.noAuth === true
    setExistingNoAuth(presetNoAuth)
    writeNoAuthDraft(EXISTING_NOAUTH_ID, presetNoAuth)
  }, [mode, providerHint, existingPresetKey, showToken])

  const baseHint = baseHintOverride || (
    protocol === 'anthropic'
      ? BASE_HINT_ANTHROPIC
      : protocol === 'gemini'
        ? BASE_HINT_GEMINI
        : BASE_HINT_OPENAI
  )
  const basePlaceholder = basePlaceholderOverride || (
    protocol === 'anthropic'
      ? BASE_PLACEHOLDER_ANTHROPIC
      : protocol === 'gemini'
        ? BASE_PLACEHOLDER_GEMINI
        : BASE_PLACEHOLDER_OPENAI
  )
  // 余额查询方案：新建模式看**预置卡**、加入已有模式看**选中的那家**（方案在
  // 提供商记录里，见 select 上方对 `list` 的用法）。空串 = 这一家不查余额，
  // 那一段整个不渲染。
  const createScheme = mode === 'create' ? presetSchemeOf(presetKey) : ''
  const existingScheme = mode === 'existing'
    ? String(list.find(item => item.id === current)?.balanceScheme || '')
    : ''
  /** 勾选框的统一处理：React 状态 + 草稿一起写（提交动作读草稿） */
  const toggleNoAuth = (id: string, setter: (next: boolean) => void) => (next: boolean) => {
    setter(next)
    writeNoAuthDraft(id, next)
  }

  return (
    <>
      <DialogSection hidden={mode !== 'create'}>
        <div data-channel-section='details' className='add-panel-head scroll-mt-4'>
          <h3>{t('基本配置')}</h3>
          <span>{t('创建渠道，并按 Key 分组添加账号。')}</span>
        </div>
        <div className='add-form'>
          <div className='add-field'>
            <Label htmlFor={NAME_ID}>
              {selfHosted ? t('站点名称') : t('名称')}
              <i className='req' aria-hidden='true'>*</i>
            </Label>
            <Input
              id={NAME_ID}
              type='text'
              maxLength={MAX_NAME_CHARS}
              aria-required='true'
              placeholder={selfHosted ? t('如：公司中转站、个人备用站') : t('如：智谱 GLM')}
              {...draftProps(NAME_ID)}
            />
            <span className='hint'>{selfHosted
              ? t('填写具体站点名称；模板类型不会作为站点身份')
              : t('1~64 个字符，账号列表里按它分组显示')}</span>
          </div>
          <div className='add-field'>
            <Label>{t('协议')}</Label>
            {/* 协议换了下方的 Base URL 提示跟着换，因此这里受控 */}
            <ChannelProtocolFields protocol={protocol} autoDetectProtocol={autoDetectProtocol}
              onProtocol={value => {
                setProtocol(value)
                setDraftValue(PROTOCOL_ID, value)
                setBaseHintOverride('')
              }}
              onAutoDetectProtocol={value => {
                setAutoDetectProtocol(value)
                setDraftValue(AUTO_DETECT_PROTOCOL_ID, String(value))
              }}
            />
            <input id={PROTOCOL_ID} type='hidden' value={protocol} readOnly />
            <input id={AUTO_DETECT_PROTOCOL_ID} type='hidden' value={String(autoDetectProtocol)} readOnly />
          </div>
          <div className='add-field'>
            <Label htmlFor={BASEURL_ID}>
              Base URL
              <i className='req' aria-hidden='true'>*</i>
            </Label>
            <Input
              id={BASEURL_ID}
              type='text'
              aria-required='true'
              placeholder={basePlaceholder}
              {...draftProps(BASEURL_ID)}
            />
            <span className='hint' id='custom-baseurl-hint'>{baseHint}</span>
          </div>
        <div className='acct-dlg-group-label'>{t('高级请求配置')}</div>
        <Collapsible open={advancedOpen} onOpenChange={setAdvancedOpen} className='acct-dlg-advanced'>
          <CollapsibleTrigger className='acct-dlg-advanced-trigger'>
            <AccountSettingsIcon name='sliders' />
            <span>{t('自定义请求头与请求体')}</span>
            <small>
              {createHeaders.some(row => row.key.trim() || row.value.trim())
                || createExtraBodyText.trim()
                || createImagesEditStyle === 'json'
                ? t('已配置')
                : t('可选')}
            </small>
            <AccountSettingsIcon name='caretRight' size={13} />
          </CollapsibleTrigger>
          <CollapsibleContent className='acct-dlg-advanced-content'>
            <CustomProviderPayloadFields
              idPrefix='custom-create'
              headers={createHeaders}
              onHeadersChange={rows => {
                setCreateHeaders(rows)
                createPayloadDraft = { ...createPayloadDraft, headers: rows }
              }}
              extraBodyText={createExtraBodyText}
              onExtraBodyTextChange={next => {
                setCreateExtraBodyText(next)
                createPayloadDraft = { ...createPayloadDraft, extraBodyText: next }
              }}
              extraBodyMode={createExtraBodyMode}
              onExtraBodyModeChange={next => {
                setCreateExtraBodyMode(next)
                createPayloadDraft = { ...createPayloadDraft, extraBodyMode: next }
              }}
              imagesEditStyle={createImagesEditStyle}
              onImagesEditStyleChange={next => {
                setCreateImagesEditStyle(next)
                createPayloadDraft = { ...createPayloadDraft, imagesEditStyle: next }
              }}
            />
          </CollapsibleContent>
        </Collapsible>
          <div className='add-field' hidden={!noAuth}>
            <Label htmlFor={APIKEY_ID}>API Key</Label>
            <Input
              id={APIKEY_ID}
              type='password'
              autoComplete='new-password'
              placeholder='sk-…'
              // 勾了「无需鉴权」就没有 key 可填（后端也按互斥归一：两个字段
              // 只能有一个成立，见 custom_accounts::add_custom_account）
              disabled={noAuth}
              {...draftProps(APIKEY_ID)}
            />
            <span className='hint'>
              {noAuth
                ? t('不需要 Key：转发与拉取模型都不发送鉴权头')
                : t('上游不要鉴权时留空，并勾选下面一项（留空又不勾会被当成未配置凭证）')}
            </span>
          </div>
          <NoAuthCheckbox
            checked={noAuth}
            note={noAuth
              ? t('已声明无需鉴权：账号会被正常选路，出网时不带任何鉴权头')
              : t('本地 Ollama、OpenCode Zen 免费档这类上游要勾上，否则账号不可用')}
            onChange={toggleNoAuth(NOAUTH_ID, setNoAuth)}
          />
          {/* 余额查询：只有预置卡带方案的家才出现（新建时方案随记录写入） */}
          <BalanceFields scheme={createScheme} prefix={BALANCE_CREATE_PREFIX} />
        </div>
        <div data-channel-section='keys' className='mt-5 scroll-mt-4'>
          {noAuth ? <p className='text-xs text-subtle'>{t('不需要 Key：转发与拉取模型都不发送鉴权头')}</p>
            : <ChannelKeyGroups key={`create-${presetKey}-${showToken}`} draftId={createDraftId(presetKey)} fieldPrefix='create-channel'
              baseUrl={() => readField(BASEURL_ID)} protocol={() => readField(PROTOCOL_ID) || protocol} />}
        </div>
      </DialogSection>

      <DialogSection hidden={mode !== 'existing'}>
        <div data-channel-section='details' className='add-panel-head scroll-mt-4'>
          <h3>{t('账号信息')}</h3>
          {/* 提供商名是用户数据，留在 JSX 里交给 React 转义（不进 dangerouslySetInnerHTML）；
              两边的中文碎片各自走 t()，全角空格是原文的一部分 */}
          <span>
            {t('添加到 ')}<b>{pickedName}</b>{t('　同一家可以放多把 key，按优先级轮换。')}
          </span>
        </div>
        <Button variant='outline' size='sm' onClick={() => setEditGroups(true)}>{t('管理渠道 Key 分组与模型')}</Button>
        <div className='add-form'>
          <div className='add-field'>
            <Label>{t('提供商')}</Label>
            <Input readOnly value={pickedProvider ? pickedName : t('该提供商已不存在（可能已被删除），请刷新后重试')} />
            <span className='hint'>{t('要添加到其他站点，请返回「已建 API」重新选择')}</span>
          </div>
          <div className='add-field'>
            <Label>Base URL</Label>
            <Input readOnly value={pickedProvider?.baseUrl || ''} />
          </div>
          <div className='add-field' hidden={!existingNoAuth}>
            <Label htmlFor={EXISTING_APIKEY_ID}>API Key</Label>
            <Input
              id={EXISTING_APIKEY_ID}
              type='password'
              autoComplete='new-password'
              placeholder='sk-…'
              disabled={existingNoAuth}
              {...draftProps(EXISTING_APIKEY_ID)}
            />
            <span className='hint'>
              {existingNoAuth
                ? t('不需要 Key：转发与拉取模型都不发送鉴权头')
                : t('上游不要鉴权时留空，并勾选下面一项（留空又不勾会被当成未配置凭证）')}
            </span>
          </div>
          <NoAuthCheckbox
            checked={existingNoAuth}
            note={existingNoAuth
              ? t('已声明无需鉴权：账号会被正常选路，出网时不带任何鉴权头')
              : t('同一家可以混着放：有 Key 的账号与无鉴权账号各按各的规则走；无需鉴权的账号也能并存多条（各自可配不同的出网代理）')}
            onChange={toggleNoAuth(EXISTING_NOAUTH_ID, setExistingNoAuth)}
          />
          {/* 余额查询：这一家登记了方案才出现（方案来自提供商记录，不能改） */}
          <BalanceFields scheme={existingScheme} prefix={BALANCE_EXISTING_PREFIX} />
          <div className='add-field' hidden={!existingNoAuth}>
            <Label htmlFor={EXISTING_NAME_ID}>{t('备注名')}</Label>
            <Input
              id={EXISTING_NAME_ID}
              type='text'
              maxLength={MAX_ACCOUNT_NAME_CHARS}
              placeholder={t('可选')}
              {...draftProps(EXISTING_NAME_ID)}
            />
            <span className='hint'>{t('留空则用提供商名称')}</span>
          </div>
        </div>
        <div data-channel-section='keys' className='mt-5 scroll-mt-4'>
          {existingNoAuth ? <p className='text-xs text-subtle'>{t('不需要 Key：转发与拉取模型都不发送鉴权头')}</p>
            : pickedProvider && <ChannelKeyGroups key={`existing-${current}-${showToken}`}
              draftId={`append-channel-${current}`} providerId={current}
              baseUrl={() => pickedProvider.baseUrl || ''} protocol={() => pickedProvider.protocol || 'chat_completions'} />}
        </div>
      </DialogSection>
      {editGroups && current && <ChannelKeyGroupsDialog providerId={current} onClose={() => setEditGroups(false)} />}
    </>
  )
}

/* ─── 底部操作条上的主按钮 ─────────────────── */

/** 提交这一屏要用到的两件事：忙态与失败提示（都由底部操作条那个组件持有） */
type FootContext = {
  presetKey: string
  providerId: string
  setBusy: (value: boolean) => void
  setHint: (message: string) => void
  setDuplicates: (providers: CustomProviderRecord[]) => void
}

/** 失败提示同时写 toast 与底部条（toast 几秒后就没了） */
function showSubmitError(context: FootContext, error: unknown): void {
  const message = describeError(error)
  toast(t('添加失败：{reason}', { reason: message }), 'err')
  context.setHint(message)
}

/** 新建模式：POST /api/custom-providers（提供商 + 首个账号一次建成） */
async function submitCreate(context: FootContext, allowDuplicate = false, target?: CustomProviderRecord): Promise<void> {
  const name = readField(NAME_ID)
  const protocol = readField(PROTOCOL_ID) || protocolOptions()[0].value
  const baseUrl = readField(BASEURL_ID)
  const apiKey = readField(APIKEY_ID)
  const noAuth = readNoAuthDraft(NOAUTH_ID)
  // 必填拦截在本地先做一次（弹窗不是 <form>，原生 required 不生效）
  if (!name) { toast(t('请填写名称'), 'err'); return }
  if (!baseUrl) { toast(t('请填写 Base URL'), 'err'); return }
  let validatedHeaders: Record<string, string> = {}
  let validatedExtraBody: Record<string, unknown> = {}
  if (!target) {
    const headersResult = parseHeaderRows(createPayloadDraft.headers, t)
    if ('error' in headersResult) {
      toast(headersResult.error, 'err')
      context.setHint(headersResult.error)
      return
    }
    const extraBodyResult = parseExtraBodyDraft(createPayloadDraft.extraBodyText, t)
    if ('error' in extraBodyResult) {
      toast(extraBodyResult.error, 'err')
      context.setHint(extraBodyResult.error)
      return
    }
    validatedHeaders = headersResult.headers
    validatedExtraBody = extraBodyResult.extraBody
  }

  await runSubmit(context.setBusy, async () => {
    if (!allowDuplicate) {
      await shared().wbProviders?.refreshCustom?.()
      const duplicates = customList().filter(provider => sameProviderEndpoint(provider, protocol, baseUrl))
      if (duplicates.length) {
        context.setDuplicates(duplicates)
        return
      }
    }
    context.setDuplicates([])
    if (target && !customList().some(provider => provider.id === target.id && sameProviderEndpoint(provider, protocol, baseUrl))) {
      toast(t('该提供商已不存在或地址已变更，请重新选择'), 'err')
      return
    }
    const payload: Record<string, unknown> = target ? { provider: target.id } : {
      name, protocol, baseUrl, autoDetectProtocol: readField(AUTO_DETECT_PROTOCOL_ID) === 'true',
    }
    // 预置家的上游特判随记录写入（转发层按这些字段修正请求，见 preset-providers.js 的 quirks）
    const preset = context.presetKey
      ? shared().wbPresetProviders?.presetOf?.(context.presetKey)
      : null
    const scheme = presetSchemeOf(context.presetKey)
    if (!target) {
      if (preset) payload.presetKey = preset.key
      const quirks = preset?.quirks || {}
      if (quirks.urlSuffix) payload.urlSuffix = quirks.urlSuffix
      if (Object.keys(validatedHeaders).length) payload.headers = validatedHeaders
      if (Object.keys(validatedExtraBody).length) {
        payload.extraBody = validatedExtraBody
        payload.extraBodyMode = createPayloadDraft.extraBodyMode
      }
      payload.imagesEditStyle = createPayloadDraft.imagesEditStyle
      if (quirks.anthropicToolType) payload.anthropicToolType = quirks.anthropicToolType
      if (preset?.clientEmulation) payload.clientEmulation = preset.clientEmulation
      if (scheme) payload.balanceScheme = scheme
    }
    // 添加到已有站点不能把新建模板的查询凭证写到另一种适配方案上。
    const balanceQuery = !target || target.balanceScheme === scheme
      ? readBalanceQuery(scheme, BALANCE_CREATE_PREFIX)
      : null
    if (balanceQuery) payload.balanceQuery = balanceQuery
    // 两个凭证字段互斥（后端也这么归一）：勾了无需鉴权就不带 apiKey 上去
    if (noAuth) payload.noAuth = true
    else payload.keyGroups = channelGroupsPayload(readChannelGroups(createDraftId(context.presetKey)))
    context.setHint('')
    try {
      if (target && !noAuth) {
        const existing = await shared().wbProviders?.customRequest?.('GET', '/api/custom-providers') as {providers?:Array<{id:string;keyGroups?:KeyGroupDraft[]}>}
        const groups = existing.providers?.find(item => item.id === target.id)?.keyGroups || []
        payload.id = target.id
        payload.keyGroups = channelGroupsPayload([...groups.map(group => ({ ...group, apiKeys: [] })), ...readChannelGroups(createDraftId(context.presetKey))])
      } else if (target && apiKey) payload.apiKey = apiKey
      const data = (await shared().wbProviders?.customRequest?.(
        'POST', target ? noAuth ? '/api/accounts' : '/api/custom-providers/update' : '/api/custom-providers', payload,
      )) as { provider?: { name?: string }; account?: { name?: string }; created?: boolean } | null
      clearFields([NAME_ID, BASEURL_ID, APIKEY_ID])
      clearChannelGroups(createDraftId(context.presetKey))
      createFieldDrafts.delete(context.presetKey)
      activeCreatePreset = undefined
      clearBalanceFields(scheme, BALANCE_CREATE_PREFIX)
      // 勾选框与草稿一起复位（下次进来是干净的默认态，不被上一家预勾影响）
      writeNoAuthDraft(NOAUTH_ID, false)
      setDraftValue(AUTO_DETECT_PROTOCOL_ID, 'false')
      resetCreatePayloadDraft()
      createPayloadDrafts.delete(context.presetKey)
      const message = target
        ? addedMessage(data?.account?.name || target.name || '', data?.created)
        : t('✅ 已创建自定义提供商「{name}」并添加账号', { name: data?.provider?.name || name })
      await afterCustomAdd(message)
    } catch (error) {
      showSubmitError(context, error)
    }
  })
}

function addedMessage(label: string, created: boolean | undefined): string {
  const suffix = label ? `：${label}` : ''
  return created !== false
    ? t('✅ {label}账号已添加{name}', { label: '', name: suffix })
    : t('✅ 已更新已有账号{name}（同一提供商内，同一把 API Key 只保留一条）', { name: suffix })
}

/** 已有模式：POST /api/accounts（custom 账号走 provider = custom-xxx 分支） */
async function submitExisting(context: FootContext): Promise<void> {
  const providerId = context.providerId
  if (!providerId || !customList().some(item => item.id === providerId)) {
    toast(t('该提供商已不存在（可能已被删除），请刷新后重试'), 'err')
    return
  }
  const noAuth = readNoAuthDraft(EXISTING_NOAUTH_ID)
  const name = readField(EXISTING_NAME_ID)
  // 余额查询方案在这一家身上（提供商记录）：要不要渲染查询凭证那段由它决定，
  // 提交时也就按它读（同一个来源，不会出现「界面上有框、提交时读错方案」）
  const scheme = String(customList().find(item => item.id === providerId)?.balanceScheme || '')
  await runSubmit(context.setBusy, async () => {
    const payload: Record<string, unknown> = { provider: providerId }
    // 与新建模式同一口径：勾了无需鉴权就不带 apiKey
    if (noAuth) payload.noAuth = true
    if (noAuth && name) payload.name = name
    const balanceQuery = readBalanceQuery(scheme, BALANCE_EXISTING_PREFIX)
    if (balanceQuery) payload.balanceQuery = balanceQuery
    context.setHint('')
    try {
      if (!noAuth) {
        const result = await shared().wbProviders?.customRequest?.('GET', '/api/custom-providers') as { providers?: Array<{id: string; keyGroups?: KeyGroupDraft[]}> }
        const provider = result.providers?.find(item => item.id === providerId)
        if (!provider) throw new Error(t('渠道不存在'))
        payload.id = providerId
        payload.keyGroups = channelGroupsPayload([...(provider.keyGroups || []).map(group => ({ ...group, apiKeys: [] })), ...readChannelGroups(`append-channel-${providerId}`)])
      }
      const data = (await shared().wbProviders?.customRequest?.(
        'POST', noAuth ? '/api/accounts' : '/api/custom-providers/update', payload,
      )) as { account?: { name?: string }; created?: boolean } | null
      clearFields([EXISTING_APIKEY_ID, EXISTING_NAME_ID])
      clearChannelGroups(`append-channel-${providerId}`)
      clearBalanceFields(scheme, BALANCE_EXISTING_PREFIX)
      writeNoAuthDraft(EXISTING_NOAUTH_ID, false)
      const label = data?.account?.name
        || customList().find(item => item.id === providerId)?.name
        || ''
      await afterCustomAdd(addedMessage(label, data?.created))
    } catch (error) {
      showSubmitError(context, error)
    }
  })
}

/**
 * 删除「加入已有」模式下选中的那一家（级联删账号）。
 *
 * 动作本身全在 `wbCustomProvidersUi.remove` 里 —— 二次确认（说明将级联删掉多少
 * 账号）、POST /api/custom-providers/remove、刷新目录与账号列表都在那边，与账号
 * 设置弹窗里的「删除提供商」共用同一条链；这里只回答两件事：删的是哪一家
 * （表单上下文中的 ID）、删完收什么尾（关弹窗 —— 名下账号连同删光，弹窗里没有可停留
 * 的上下文了）。
 */
async function removeExistingProvider(providerId: string): Promise<void> {
  if (!providerId) { toast(t('请先选择一个自定义提供商'), 'err'); return }
  const remover = shared().wbCustomProvidersUi?.remove
  if (typeof remover !== 'function') { toast(t('删除功能不可用（脚本未就绪）'), 'err'); return }
  await runSubmit(() => {}, async () => {
    const removed = await remover(providerId)
    if (removed) shared().wbAddAccountModal?.close?.()
  })
}

export function CustomFootActions({
  mode,
  presetKey,
  providerId,
}: {
  mode: CustomMode
  presetKey: string
  providerId: string
}): React.ReactElement {
  const [busy, setBusy] = React.useState(false)
  const [hint, setHint] = React.useState('')
  const [duplicates, setDuplicates] = React.useState<CustomProviderRecord[]>([])
  const context: FootContext = { presetKey, providerId, setBusy, setHint, setDuplicates }

  return (
    <>
      {duplicates.length ? (
        <DuplicateProviderDialog
          providers={duplicates}
          onClose={() => setDuplicates([])}
          onCreate={() => { void submitCreate(context, true) }}
          onExisting={provider => { void submitCreate(context, true, provider) }}
        />
      ) : null}
      <span className={`add-foot-hint${hint ? ' err' : ''}`} id='add-form-foot-hint'>{hint}</span>
      <span className='add-foot-actions' id='add-form-foot-actions'>
        {mode === 'existing' ? (
          <Button
            id={REMOVE_BUTTON_ID}
            variant='destructive'
            title={t('级联删除名下全部账号，不可恢复')}
            onClick={() => { void removeExistingProvider(providerId) }}
          >
            {t('删除此提供商')}
          </Button>
        ) : null}
        {/* 两颗主按钮都常驻、按模式切显隐（与旧实现一致：文案与提交函数成对写在一处） */}
        <Button
          id={CREATE_BUTTON_ID}
          hidden={mode !== 'create'}
          disabled={busy}
          onClick={() => { void submitCreate(context) }}
        >
          {busy && mode === 'create' ? t('提交中…') : t('添加渠道')}
        </Button>
        <Button
          id={EXISTING_BUTTON_ID}
          hidden={mode !== 'existing'}
          disabled={busy}
          onClick={() => { void submitExisting(context) }}
        >
          {busy && mode === 'existing' ? t('提交中…') : t('添加账号')}
        </Button>
      </span>
    </>
  )
}
