import * as Dialog from '@radix-ui/react-dialog'
import { ask } from '@tauri-apps/plugin-dialog'
import { Check, ExternalLink, ListChecks, LoaderCircle, RefreshCw, Smartphone, X } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { errorMessage, nativeAvailable } from '../../services/tauri/client'
import { failoverApi, providers } from '../../services/tauri/failover'
import type { AgentUsage, FailoverSettings, Provider } from '../../services/tauri/failover'
import { setupApi } from '../../services/tauri/setup'
import type { AgentCheck, SetupAction } from '../../services/tauri/setup'
import { providerLabel } from '../agent-failover/model'
import { ProviderIcon } from '../agent-failover/ProviderIcon'
import { saveFailoverSettings, setFailoverSettings } from '../agent-failover/useManagedTasks'
import { openPhoneConnection } from '../mobile-companion/PhoneConnection'
import { agentState, autoAgentReady, loginCommand, recommendedSettings } from './model'
import type { AgentState } from './model'
import './setup.css'

const seenKey = 'flowdeck-setup-seen'

interface Job {
  action: SetupAction
  running: boolean
  lines: string[]
  url?: string
  error?: string
}

const stateLabel: Record<AgentState, string> = {
  checking: '확인 중',
  missing: '설치 필요',
  login: '로그인 필요',
  ready: '연결됨',
}

function readSeen() {
  try {
    return localStorage.getItem(seenKey) === '1'
  } catch {
    return false
  }
}

function AgentRow({ provider, check, state, job, onRun, onCancel }: {
  provider: Provider
  check?: AgentCheck
  state: AgentState
  job?: Job
  onRun: (action: SetupAction) => void
  onCancel: () => void
}) {
  const name = providerLabel[provider]
  const detail = state === 'checking' ? '확인하는 중…'
    : state === 'missing' ? check?.installNote ?? '이 Mac에 설치되어 있지 않습니다.'
      : state === 'login' ? `${check?.version ?? '설치됨'} · 로그인하면 바로 쓸 수 있습니다.`
        : check?.version ?? '설치됨'
  const showLog = job && (job.running || job.error)
  return (
    <li className="setup-agent" data-state={state}>
      <ProviderIcon provider={provider} size={18} />
      <div className="setup-agent-info">
        <strong>{name}</strong>
        <span className="muted" title={check?.path}>{detail}</span>
      </div>
      <div className="setup-agent-action">
        {job?.running ? (
          <>
            <span className="setup-progress"><LoaderCircle size={14} aria-hidden="true" />
              {job.action === 'login' ? '브라우저에서 로그인하세요' : '설치 중…'}</span>
            <button type="button" className="normal-button" onClick={onCancel}>취소</button>
          </>
        ) : state === 'missing' && check?.install ? (
          <button type="button" className="normal-button" onClick={() => onRun('install')} aria-label={`${name} 설치`}>설치</button>
        ) : state === 'login' ? (
          <button type="button" className="primary-button" onClick={() => onRun('login')} aria-label={`${name} 로그인`}>로그인</button>
        ) : (
          <span className="setup-state" data-state={state}>{state === 'ready' && <Check size={14} aria-hidden="true" />}{stateLabel[state]}</span>
        )}
      </div>
      {showLog && (
        <div className="setup-agent-log" role={job.error ? 'alert' : 'status'}>
          {job.error && <p className="setup-error">{job.error}</p>}
          {job.running && job.action === 'login' && (
            <p className="muted">브라우저가 열리면 로그인을 마치세요. 끝나면 자동으로 확인합니다.
              {job.url && <> 열리지 않으면 <a href={job.url} target="_blank" rel="noopener noreferrer">로그인 페이지 열기 <ExternalLink size={12} aria-hidden="true" /></a></>}
            </p>
          )}
          {job.error && job.action === 'login' && <p className="muted">터미널에서 직접 하려면 <code>{loginCommand[provider]}</code>를 실행하세요.</p>}
          {job.lines.length > 0 && <pre aria-label={`${name} 출력`}>{job.lines.join('\n')}</pre>}
        </div>
      )}
    </li>
  )
}

export function SetupChecklist() {
  const [open, setOpen] = useState(false)
  const [checks, setChecks] = useState<AgentCheck[]>()
  const [usage, setUsage] = useState<AgentUsage[]>()
  const [settings, setSettings] = useState<FailoverSettings>()
  const [jobs, setJobs] = useState<Partial<Record<Provider, Job>>>({})
  const [checking, setChecking] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')

  // A sign-in probe starts each CLI, so only an explicit check or the first run asks for it.
  const recheck = useCallback(async (probe: boolean) => {
    setChecking(true)
    setError('')
    try {
      const [found, status, saved] = await Promise.all([
        setupApi.check(), probe ? failoverApi.refresh() : failoverApi.status(), failoverApi.settings(),
      ])
      setChecks(found)
      setUsage(status)
      setSettings(saved)
      setFailoverSettings(saved)
      return { found, status, saved }
    } catch (reason) {
      setError(errorMessage(reason))
    } finally {
      setChecking(false)
    }
  }, [])

  const states = Object.fromEntries(providers.map((provider) => [provider, agentState(
    checks?.find((check) => check.provider === provider), usage?.find((status) => status.provider === provider),
  )])) as Record<Provider, AgentState>
  const ready = providers.filter((provider) => states[provider] === 'ready')
  const autoReady = autoAgentReady(settings, ready)

  useEffect(() => {
    if (!nativeAvailable) return
    const seen = readSeen()
    void recheck(!seen).then((result) => {
      if (!result || seen) return
      const signedIn = providers.filter((provider) => agentState(
        result.found.find((check) => check.provider === provider), result.status.find((status) => status.provider === provider),
      ) === 'ready')
      if (!autoAgentReady(result.saved, signedIn)) setOpen(true)
    })
  }, [recheck])

  useEffect(() => {
    if (!nativeAvailable) return
    const listening = setupApi.onOutput(({ provider, line, url }) => setJobs((current) => {
      const job = current[provider]
      if (!job?.running) return current
      return { ...current, [provider]: { ...job, lines: [...job.lines, line].slice(-6), url: job.url ?? url } }
    }))
    return () => { void listening.then((stop) => stop()) }
  }, [])

  const updateJob = (provider: Provider, change: Partial<Job>) =>
    setJobs((current) => ({ ...current, [provider]: { ...current[provider]!, ...change } }))

  async function run(provider: Provider, action: SetupAction) {
    const check = checks?.find((item) => item.provider === provider)
    if (action === 'install' && !await ask(
      `${providerLabel[provider]}의 공식 설치 명령을 이 Mac에서 실행합니다.\n\n${check?.install}`,
      { title: 'Agent CLI 설치', kind: 'info', okLabel: '설치', cancelLabel: '취소' },
    )) return
    setJobs((current) => ({ ...current, [provider]: { action, running: true, lines: [] } }))
    try {
      const succeeded = await setupApi.run(provider, action)
      updateJob(provider, {
        running: false,
        error: succeeded ? undefined
          : action === 'install' ? '설치하지 못했습니다. 아래 출력을 확인하세요.' : '로그인을 마치지 못했습니다. 다시 시도하세요.',
      })
      if (succeeded) await recheck(true)
    } catch (reason) {
      updateJob(provider, { running: false, error: errorMessage(reason) })
    }
  }

  async function enableAutoAgent() {
    setSaving(true)
    setError('')
    try {
      const before = await failoverApi.settings()
      const updates = recommendedSettings(before, ready)
      if (await saveFailoverSettings(before, updates)) setSettings(updates)
    } catch (reason) {
      setError(errorMessage(reason))
    } finally {
      setSaving(false)
    }
  }

  function changeOpen(next: boolean) {
    setOpen(next)
    if (next) {
      void recheck(true)
      return
    }
    try {
      localStorage.setItem(seenKey, '1')
    } catch { /* The checklist opens again next time, which is harmless. */ }
  }

  const done = autoReady
  const names = ready.map((provider) => providerLabel[provider]).join(', ')
  return (
    <Dialog.Root open={open} onOpenChange={changeOpen}>
      <Dialog.Trigger asChild>
        <IconButton label={done ? '연결 준비' : '연결 준비 (설정 필요)'} className="setup-trigger" data-attention={!done && checks !== undefined}>
          <ListChecks size={20} aria-hidden="true" />
        </IconButton>
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="workspace-overlay" />
        <Dialog.Content className="workspace-dialog setup-dialog">
          <header className="setup-header">
            <div className="dialog-heading">
              <Dialog.Title>연결 준비</Dialog.Title>
              <Dialog.Close asChild><IconButton label="연결 준비 닫기"><X size={19} aria-hidden="true" /></IconButton></Dialog.Close>
            </div>
            <Dialog.Description className="muted">
              {done ? `준비가 끝났습니다. ${names}로 Agent 작업을 시작할 수 있습니다.`
                : '이 Mac에 있는 Agent CLI를 찾아 연결합니다. 버튼만 누르면 됩니다.'}
            </Dialog.Description>
          </header>

          <section className="setup-step" aria-labelledby="setup-agents">
            <div className="setup-step-heading">
              <h3 id="setup-agents">1. Agent 연결</h3>
              <button type="button" className="setup-recheck" disabled={checking} onClick={() => void recheck(true)}>
                <RefreshCw size={13} aria-hidden="true" data-spinning={checking || undefined} />{checking ? '확인 중' : '다시 확인'}
              </button>
            </div>
            <p className="muted">하나만 연결해도 됩니다. 여러 개를 연결하면 사용량이 다 떨어졌을 때 다른 Agent가 이어서 일합니다.</p>
            <ul className="setup-agents">
              {providers.map((provider) => (
                <AgentRow key={provider} provider={provider} check={checks?.find((check) => check.provider === provider)}
                  state={states[provider]} job={jobs[provider]} onRun={(action) => void run(provider, action)}
                  onCancel={() => void setupApi.cancel(provider)} />
              ))}
            </ul>
          </section>

          <section className="setup-step" aria-labelledby="setup-auto">
            <h3 id="setup-auto">2. Auto Agent 켜기</h3>
            {autoReady ? (
              <p className="setup-done"><Check size={15} aria-hidden="true" />켜짐 · {names}</p>
            ) : (
              <>
                <p className="muted">{ready.length
                  ? `연결된 ${names}에게 홈과 휴대폰에서 일을 맡길 수 있게 합니다.`
                  : '먼저 위에서 Agent를 하나 이상 연결하세요.'}</p>
                <button type="button" className="primary-button" disabled={!ready.length || saving}
                  onClick={() => void enableAutoAgent()}>{saving ? '저장 중…' : 'Auto Agent 켜기'}</button>
              </>
            )}
          </section>

          <section className="setup-step" aria-labelledby="setup-phone">
            <h3 id="setup-phone">3. 휴대폰 연결 <small className="muted">선택</small></h3>
            <p className="muted">휴대폰에서 Agent에게 일을 맡기고 질문에 답할 수 있습니다. Mac과 휴대폰에 Tailscale이 필요합니다.</p>
            <button type="button" className="normal-button" onClick={() => {
              changeOpen(false)
              openPhoneConnection()
            }}><Smartphone size={15} aria-hidden="true" />모바일 연결 열기</button>
          </section>

          {error && <p className="setup-error" role="alert">{error}</p>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
