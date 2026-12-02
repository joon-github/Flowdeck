import { agentReviewApi } from '../../services/tauri/agent-review'
import type { AgentReviewComment } from '../../services/tauri/agent-review'
import { errorMessage } from '../../services/tauri/client'

type Snapshot = { ready: boolean, comments: AgentReviewComment[], error?: string }
type Change = (comments: AgentReviewComment[]) => AgentReviewComment[] | Promise<AgentReviewComment[]>

class ReviewStore {
  private snapshot: Snapshot = { ready: false, comments: [] }
  private listeners = new Set<() => void>()
  private loading?: Promise<void>
  private writing = Promise.resolve()

  constructor(private repositoryId: string, private rootPath: string) {}

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }
  getSnapshot = () => this.snapshot

  private set(snapshot: Snapshot) {
    this.snapshot = snapshot
    for (const listener of this.listeners) listener()
  }

  load = () => {
    if (this.snapshot.ready) return Promise.resolve()
    this.loading ??= agentReviewApi.load(this.repositoryId).then((comments) => {
      if (!Array.isArray(comments)) throw new Error('리뷰 의견을 읽을 수 없습니다.')
      this.set({ ready: true, comments: comments.filter((entry) => entry.repositoryId === this.repositoryId
        && entry.worktreePath === this.rootPath) })
    }).catch((error: unknown) => {
      this.set({ ready: false, comments: [], error: errorMessage(error) })
    }).finally(() => { this.loading = undefined })
    return this.loading
  }

  change = (change: Change) => {
    const write = this.writing.then(async () => {
      await this.load()
      const { ready, comments, error } = this.snapshot
      if (!ready) throw new Error(error ?? '리뷰 의견을 읽을 수 없습니다.')
      const next = await change(comments)
      if (next.length === comments.length && next.every((entry, index) => entry === comments[index])) return
      await agentReviewApi.save(this.repositoryId, next)
      this.set({ ready: true, comments: next })
    })
    this.writing = write.catch(() => {})
    return write
  }
}

const stores = new Map<string, ReviewStore>()

export function worktreeReviews(repositoryId: string, rootPath: string) {
  const key = JSON.stringify([repositoryId, rootPath])
  let store = stores.get(key)
  if (!store) {
    store = new ReviewStore(repositoryId, rootPath)
    stores.set(key, store)
  }
  return store
}
