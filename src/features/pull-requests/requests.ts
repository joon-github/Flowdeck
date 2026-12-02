import { useEffect, useState } from 'react'
import { errorMessage } from '../../services/tauri/client'
import type { PullAiResult, PullSummary } from '../../services/tauri/pull-requests'
import type { Repository } from '../../services/tauri/types'
import { useWorkspace } from '../../stores/workspace'
import { aiRequest, resolveCommitAi } from '../ai/commit-ai'

export function useRead<T>(load: (() => Promise<T>) | null) {
  const [version, setVersion] = useState(0)
  const [result, setResult] = useState<{ load: () => Promise<T>; version: number; data?: T; error?: string }>()
  useEffect(() => {
    if (!load) return
    let current = true
    load().then((data) => { if (current) setResult({ load, version, data }) })
      .catch((error: unknown) => { if (current) setResult({ load, version, error: errorMessage(error) }) })
    return () => { current = false }
  }, [load, version])
  return {
    data: result && result.load === load && result.version === version ? result.data : undefined,
    error: result && result.load === load && result.version === version ? result.error : undefined,
    reload: () => setVersion((value) => value + 1),
  }
}

export function pullAiSettings(repository: Repository) {
  const { preferences, agentCommandsFor } = useWorkspace.getState()
  return aiRequest(resolveCommitAi(preferences, repository.rootPath), agentCommandsFor(repository.rootPath))
}

export function aiError(result: PullAiResult) {
  if (result.status !== 'completed') {
    throw new Error(result.message || 'AI 응답을 받지 못했습니다. 다시 시도하세요.')
  }
}

export function pullState(pull: PullSummary) {
  if (pull.state === 'MERGED') return '머지됨'
  if (pull.state === 'CLOSED') return '닫힘'
  return pull.isDraft ? '초안' : '열림'
}
