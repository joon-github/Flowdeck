import { useEffect, useState } from 'react'
import { errorMessage } from '../../services/tauri/client'
import type { PullAiResult, PullSummary } from '../../services/tauri/pull-requests'
import type { Repository } from '../../services/tauri/types'
import { useWorkspace } from '../../stores/workspace'
import { aiRequest, resolveCommitAi } from '../ai/commit-ai'

export function useRead<T>(load: () => Promise<T>) {
  const [version, setVersion] = useState(0)
  const [result, setResult] = useState<{ data?: T; error?: string }>({})
  useEffect(() => {
    let current = true
    setResult({})
    load().then((data) => { if (current) setResult({ data }) })
      .catch((error: unknown) => { if (current) setResult({ error: errorMessage(error) }) })
    return () => { current = false }
  }, [load, version])
  return { ...result, reload: () => setVersion((value) => value + 1) }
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
