import { create } from 'zustand'
import type { Agent } from '../../services/tauri/schedule'

export interface ScheduleDraft {
  repositoryId: string
  agent: Agent
  prompt: string
}

const store = create<{ draft?: ScheduleDraft }>(() => ({}))

export function openScheduleDraft(draft: ScheduleDraft) {
  store.setState({ draft })
}

export function takeScheduleDraft() {
  const { draft } = store.getState()
  if (draft) store.setState({ draft: undefined })
  return draft
}

export function useScheduleDraft() {
  return store((state) => state.draft)
}
