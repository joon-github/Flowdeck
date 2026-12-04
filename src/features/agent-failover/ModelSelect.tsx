import { useEffect, useState } from 'react'
import { failoverApi } from '../../services/tauri/failover'
import type { ModelOption, Provider } from '../../services/tauri/failover'

export function useAgentModels(provider?: Provider) {
  const [state, setState] = useState<{ provider?: Provider; models: ModelOption[]; error: string }>({ models: [], error: '' })
  useEffect(() => {
    if (!provider) return
    let current = true
    // The backend keeps the list for a while, so asking again on mount is cheap.
    failoverApi.models(provider).then(
      (models) => { if (current) setState({ provider, models, error: '' }) },
      (reason) => { if (current) setState({ provider, models: [], error: String(reason) }) },
    )
    return () => { current = false }
  }, [provider])
  const ready = state.provider === provider
  return { models: ready ? state.models : [], error: ready ? state.error : '', loading: Boolean(provider) && !ready }
}

export function ModelSelect({ provider, value, onChange, disabled, className, label = '모델' }: {
  provider: Provider
  value: string
  onChange: (model: string) => void
  disabled?: boolean
  className?: string
  label?: string
}) {
  const { models, error, loading } = useAgentModels(provider)
  const listed = models.some((model) => model.id === value)
  const title = error || models.find((model) => model.id === value)?.description
  return (
    <select className={className} aria-label={label} value={value} disabled={disabled} title={title}
      onChange={(event) => onChange(event.target.value)}>
      <option value="">{loading ? '모델 불러오는 중…' : '기본 모델'}</option>
      {value && !listed && <option value={value}>{value}</option>}
      {models.map((model) => <option key={model.id} value={model.id}>{model.label}</option>)}
    </select>
  )
}
