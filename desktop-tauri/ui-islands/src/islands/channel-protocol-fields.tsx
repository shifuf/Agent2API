import * as React from 'react'
import { Field, FieldDescription, FieldLabel, SegmentedControl, Select, SelectContent, SelectItem, SelectTrigger, SelectValue, Switch } from '@ui'
import { t } from '../i18n'
import { shared } from './add-account-bridge'

const PRIMARY_PROTOCOLS = [
  { value: 'chat_completions', label: t('OpenAI 兼容') },
  { value: 'responses', label: 'OpenAI Responses' },
  { value: 'anthropic', label: t('Anthropic 兼容') },
  { value: 'gemini', label: t('Gemini 兼容') },
  { value: 'systemone', label: 'System One' },
]
const OTHER_PROTOCOLS = [
  { value: 'images', label: 'OpenAI - Images (/images/generations)' },
  { value: 'embeddings', label: 'OpenAI - Embeddings' },
  { value: 'rerank', label: 'Rerank (/rerank)' },
  { value: 'decisions', label: 'OpenAI - Decisions (/decisions)' },
]

export function ChannelProtocolFields({ protocol, onProtocol, autoDetectProtocol, onAutoDetectProtocol, disabled = false }: {
  protocol: string
  onProtocol(value: string): void
  autoDetectProtocol: boolean
  onAutoDetectProtocol(value: boolean): void
  disabled?: boolean
}) {
  const switchId = React.useId()
  const options = shared().wbProviders?.PROTOCOL_OPTIONS || [...PRIMARY_PROTOCOLS, ...OTHER_PROTOCOLS]
  const others = options.filter(option => !PRIMARY_PROTOCOLS.some(primary => primary.value === option.value))
  const selectedOther = others.find(option => option.value === protocol)
  const supportsDetection = ['chat_completions', 'responses', 'anthropic', 'gemini'].includes(protocol)
  return <div className='flex min-w-0 flex-col gap-2'>
    <Field orientation='horizontal' className='max-w-full overflow-x-auto'>
      <SegmentedControl aria-label={t('协议')} value={protocol} onValueChange={onProtocol}
        options={PRIMARY_PROTOCOLS} disabled={disabled} />
    </Field>
    <div className='flex flex-wrap items-center gap-3'>
      {others.length > 0 && <Field orientation='horizontal'><Select value={selectedOther?.value || ''} disabled={disabled}
        onValueChange={value => { if (value) onProtocol(String(value)) }}>
        <SelectTrigger aria-label={t('其他协议')} className='w-auto min-w-[140px]'>
          <SelectValue placeholder={t('其他协议')}>{selectedOther?.label || t('其他协议')}</SelectValue>
        </SelectTrigger>
        <SelectContent>{others.map(option => <SelectItem key={option.value} value={option.value}>{option.label}</SelectItem>)}</SelectContent>
      </Select></Field>}
      <Field orientation='horizontal' className='gap-2'>
        <Switch id={switchId} checked={autoDetectProtocol} onCheckedChange={onAutoDetectProtocol} disabled={disabled || !supportsDetection}
          aria-label={t('自动检测协议')} />
        <FieldLabel htmlFor={switchId} className='text-xs'>{t('自动检测协议')}</FieldLabel>
        <FieldDescription>{t('文本接口自动切换，单模型协议设置优先')}</FieldDescription>
      </Field>
    </div>
  </div>
}
