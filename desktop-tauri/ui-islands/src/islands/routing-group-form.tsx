import * as React from 'react'
import { Button, Field, FieldLabel, Input, SegmentedControl } from '@ui'
import { t } from '../i18n'
import { providerOf } from './accounts-domain'
import type { AccountRecord } from './accounts-shared'
import type { RouteGroup, RouteKind, RouteMember, RouteMemberAccountScope, RouteModelChoice, RouteModelMatcher } from './routing-types'
import { RoutingSelect } from './routing-select'
import { accountCanRouteModel } from '../../../ui-shared/account-model-scope'
export { accountCanRouteModel } from '../../../ui-shared/account-model-scope'

export type RoutingGroupFields = Pick<RouteGroup, 'name' | 'model' | 'description' | 'ownedBy' | 'matchers'>
export const normalizeRouteModel = (text: string) => text.trim().replace(/[A-Z]/g, letter => letter.toLowerCase())
export const limitCodePoints = (text: string, max: number) => Array.from(text).slice(0, max).join('')
export const normalizedMatchers = (fields: RoutingGroupFields) => (fields.matchers || []).map(matcher => ({ ...matcher, pattern: normalizeRouteModel(matcher.pattern) }))
export const matcherLabel = (mode: RouteModelMatcher['mode']) => ({ exact: t('精确匹配'), prefix: t('前缀匹配'), suffix: t('后缀匹配'), contains: t('包含匹配') })[mode]
export const ROUTING_MEMBER_LIMIT = 256
export const routeModelKey = (choice: Pick<RouteModelChoice, 'provider' | 'model'>) => `${choice.provider}\0${choice.model.toLowerCase()}`
const routeModelControlCharacters = /[\u0000-\u001f\u007f-\u009f]/
const matcherFormatError = () => t('匹配文本不能为空或包含控制字符，最长 256 个字符，最多添加 64 条规则')

export function newRouteId() {
  if (typeof globalThis.crypto?.randomUUID === 'function') return crypto.randomUUID()
  const bytes = globalThis.crypto?.getRandomValues(new Uint8Array(16))
  return bytes ? `route-${Array.from(bytes, byte => byte.toString(16).padStart(2, '0')).join('')}`
    : `route-${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`
}

export function routeGroupFieldsError(fields: RoutingGroupFields, reserved: RouteGroup[], currentId = '') {
  if (routeModelControlCharacters.test(fields.model)) return t('对外模型 ID 格式不正确')
  const alias = normalizeRouteModel(fields.model)
  if (!fields.name.trim() || !alias) return t('请填写组名和对外模型 ID')
  if (Array.from(alias).length > 256) return t('对外模型 ID 格式不正确')
  const conflict = reserved.find(group => group.id !== currentId && group.model.toLowerCase() === alias)
  if (conflict) {
    return t('对外模型 ID 已被路由组「{name}」占用', { name: conflict.name || conflict.model })
  }
  const owner = (fields.ownedBy || '').trim()
  if (owner.length > 64 || /[\u0000-\u001f\u007f]/.test(owner)) {
    return t('归属厂商不能超过 64 个字符或包含控制字符')
  }
  const matchers = fields.matchers || []
  if (matchers.length > 64 || matchers.some(({ pattern }) => {
    if (routeModelControlCharacters.test(pattern)) return true
    const length = Array.from(pattern.trim()).length
    return length === 0 || length > 256
  })) {
    return matcherFormatError()
  }
  if (new Set(normalizedMatchers(fields).map(matcher => `${matcher.mode}\0${matcher.pattern}`)).size !== matchers.length) {
    return t('模型匹配规则重复，请删除重复项')
  }
  return ''
}

export const memberAccountScope = (member: Pick<RouteMember, 'accountScope'>): RouteMemberAccountScope =>
  member.accountScope === 'all' ? 'all' : 'selected'

export function isMemberAccountJoined(
  member: Pick<RouteMember, 'accountScope' | 'accounts' | 'excludedAccounts'>,
  accountId: string,
): boolean {
  if ((member.excludedAccounts || []).includes(accountId)) return false
  if (memberAccountScope(member) === 'all') {
    return true
  }
  return member.accounts.includes(accountId)
}

export function effectiveMemberAccountIds(
  member: Pick<RouteMember, 'provider' | 'accountScope' | 'accounts' | 'excludedAccounts' | 'accountOrderMode'> & Partial<Pick<RouteMember, 'model'>>,
  accounts: AccountRecord[],
  liveOrder?: string[],
): string[] {
  const providerAccountIds = accounts
    .filter(account => providerOf(account) === member.provider
      && (!member.model || accountCanRouteModel(account, member.model)))
    .map(account => account.id)
  const excluded = new Set(member.excludedAccounts || [])
  if (memberAccountScope(member) !== 'all') {
    const selected = member.accounts.filter(id => !excluded.has(id))
    if (member.accountOrderMode !== 'manual' && liveOrder?.length) {
      const rank = new Map(liveOrder.map((id, i) => [id, i]))
      return selected.sort((a, b) => (rank.get(a) ?? Number.MAX_SAFE_INTEGER) - (rank.get(b) ?? Number.MAX_SAFE_INTEGER))
    }
    return selected
  }
  const availableSet = new Set(providerAccountIds)
  const orderedGroupIds = liveOrder?.length
    ? [...liveOrder.filter(id => availableSet.has(id)), ...providerAccountIds.filter(id => !liveOrder.includes(id))]
    : providerAccountIds
  const allIncluded = orderedGroupIds.filter(id => !excluded.has(id))
  if (member.accountOrderMode === 'manual' && member.accounts.length) {
    const includedSet = new Set(allIncluded)
    const explicit = member.accounts.filter(id => includedSet.has(id))
    const explicitSet = new Set(explicit)
    return [...explicit, ...allIncluded.filter(id => !explicitSet.has(id))]
  }
  return allIncluded
}

export function createRouteMembers(choices: RouteModelChoice[], _accounts: AccountRecord[]): RouteMember[] {
  return choices.map(choice => ({
    id: newRouteId(),
    provider: choice.provider,
    model: choice.model,
    included: true,
    accountScope: 'all',
    weight: 1,
    accountOrderMode: 'followGroup',
    accounts: [],
    excludedAccounts: [],
  }))
}

export function RoutingKindSelect({ value, onChange, disabled = false }: { value: RouteKind; onChange(value: RouteKind): void; disabled?: boolean }) {
  return <SegmentedControl aria-label={t('请求接口')} value={value} disabled={disabled} className='routing-create-types'
    options={[{ value: 'chat', label: t('对话') }, { value: 'image', label: t('图像') }, { value: 'embedding', label: t('向量嵌入') }, { value: 'rerank', label: t('文档重排') }, { value: 'decision', label: t('决策评估') }]} onValueChange={onChange} />
}

export function RoutingGroupForm({ value, onChange, disabled = false }: {
  value: RoutingGroupFields; onChange(value: RoutingGroupFields): void; disabled?: boolean
}) {
  const id = React.useId()
  const [pasteError, setPasteError] = React.useState('')
  const matchers = value.matchers || []
  const updateFields = (fields: RoutingGroupFields) => {
    setPasteError('')
    onChange(fields)
  }
  const checkPaste = (event: React.ClipboardEvent<HTMLInputElement>, errorMessage: () => string) => {
    // Single-line inputs remove line breaks before onChange.
    if (routeModelControlCharacters.test(event.clipboardData.getData('text/plain'))) {
      event.preventDefault()
      setPasteError(errorMessage())
    }
  }
  return <><div className='routing-group-form'>
    <Field><FieldLabel htmlFor={`${id}-name`}>{t('组名')}</FieldLabel><Input id={`${id}-name`} maxLength={64} disabled={disabled}
      value={value.name} placeholder={t('例如：日常省钱')} onChange={event => onChange({ ...value, name: event.currentTarget.value })} /></Field>
    <Field><FieldLabel htmlFor={`${id}-model`}>{t('对外模型 ID')}</FieldLabel><Input id={`${id}-model`} disabled={disabled}
      className='font-mono' value={value.model} placeholder='budget-chat'
      onPaste={event => checkPaste(event, () => t('对外模型 ID 格式不正确'))}
      onChange={event => updateFields({ ...value, model: limitCodePoints(event.currentTarget.value, 256) })} /></Field>
    <Field><FieldLabel htmlFor={`${id}-owned-by`}>{t('归属厂商（owned_by，可选）')}</FieldLabel><Input id={`${id}-owned-by`} maxLength={64} disabled={disabled}
      className='font-mono' value={value.ownedBy || ''} placeholder={t('留空自动识别（如 openai、anthropic）')} onChange={event => onChange({ ...value, ownedBy: event.currentTarget.value })} /></Field>
  </div><fieldset className='mt-4 min-w-0 space-y-2'>
    <legend className='text-[11.5px] text-muted-foreground'>{t('模型别名与重定向')}</legend>
    <p className='routing-config-note'>{t('匹配到的请求使用本组的参与模型。可用精确别名，也可按前缀、后缀或包含文本匹配。')}</p>
    {matchers.map((matcher, index) => <div className='flex items-center gap-2' key={index}>
      <RoutingSelect label={t('匹配方式')} value={matcher.mode} disabled={disabled}
        options={[[ 'exact', t('精确匹配') ], ['prefix', t('前缀匹配')], ['suffix', t('后缀匹配')], ['contains', t('包含匹配')]]}
        onChange={mode => onChange({ ...value, matchers: matchers.map((item, position) => position === index ? { ...item, mode: mode as typeof matcher.mode } : item) })} />
      <Input className='min-w-0 flex-1 font-mono' aria-label={t('匹配文本')} disabled={disabled} value={matcher.pattern}
        placeholder='deepseek-v4.1-flash' onPaste={event => checkPaste(event, matcherFormatError)}
        onChange={event => updateFields({ ...value, matchers: matchers.map((item, position) => position === index ? { ...item, pattern: limitCodePoints(event.currentTarget.value, 256) } : item) })} />
      <Button variant='ghost' size='sm' disabled={disabled} onClick={() => updateFields({ ...value, matchers: matchers.filter((_, position) => position !== index) })}>{t('删除')}</Button>
    </div>)}
    <Button variant='outline' size='sm' disabled={disabled || matchers.length >= 64}
      onClick={() => onChange({ ...value, matchers: [...matchers, { mode: 'exact', pattern: '' }] })}>{t('添加匹配规则')}</Button>
    {matchers.length ? <p className='routing-config-note'>{t('对外模型 ID 优先于精确别名；其他规则优先匹配文本更长的规则，同长度依次为前缀、后缀、包含。')}</p> : null}
  </fieldset>{pasteError ? <p className='routing-config-error' role='alert'>{pasteError}</p> : null}</>
}
