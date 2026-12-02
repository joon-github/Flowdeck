import { useEffect, useState } from 'react'
import { api } from '../../services/tauri/client'
import { scheduleApi } from '../../services/tauri/schedule'
import type { Repository } from '../../services/tauri/types'
import { useWorkspace } from '../../stores/workspace'

export const WORKSPACE_NAME = '예약 작업 공간'
export const WORKSPACE_OPTION = '__scheduled-workspace__'

let cachedPath: Promise<string> | undefined

function workspacePath() {
  cachedPath ??= scheduleApi.workspacePath().catch((reason: unknown) => {
    cachedPath = undefined
    throw reason
  })
  return cachedPath
}

const normalize = (path: string) => path.replace(/\/+$/, '')

export function isScheduledWorkspace(repository: Repository, path: string | undefined) {
  return Boolean(path) && normalize(repository.rootPath) === normalize(path ?? '')
}

export function useScheduledWorkspacePath() {
  const [path, setPath] = useState<string>()
  useEffect(() => {
    let active = true
    workspacePath().then((value) => { if (active) setPath(value) }).catch(() => undefined)
    return () => { active = false }
  }, [])
  return path
}

export async function ensureScheduledWorkspace() {
  const path = await scheduleApi.prepareWorkspace()
  let repository = await api.add(path)
  useWorkspace.getState().add(repository)
  if (repository.name !== WORKSPACE_NAME) {
    repository = await api.rename(repository.id, WORKSPACE_NAME)
    useWorkspace.getState().rename(repository)
  }
  return repository
}
