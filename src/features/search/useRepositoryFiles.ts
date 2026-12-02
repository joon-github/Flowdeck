import { useEffect, useState } from 'react'
import { searchApi } from '../../services/tauri/search'

const cache = new Map<string, string[]>()

/** Lists repository files while `enabled`, showing the last known list until the fresh one arrives. */
export function useRepositoryFiles(repositoryId: string, enabled: boolean, revision?: number) {
  const [paths, setPaths] = useState<string[] | null>(() => cache.get(repositoryId) ?? null)
  const [error, setError] = useState('')

  useEffect(() => {
    if (!enabled) return
    setError('')
    setPaths(cache.get(repositoryId) ?? null)
    let current = true
    searchApi.files(repositoryId).then((files) => {
      cache.set(repositoryId, files)
      if (current) setPaths(files)
    }).catch((reason: unknown) => { if (current) setError(String(reason)) })
    return () => { current = false }
  }, [enabled, repositoryId, revision])

  return { paths, error }
}
