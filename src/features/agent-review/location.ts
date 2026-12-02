import { Text } from '@codemirror/state'
import { agentReviewApi } from '../../services/tauri/agent-review'
import type { AgentReviewComment } from '../../services/tauri/agent-review'
import { api } from '../../services/tauri/client'
import type { GitStatus, HistoryFile } from '../../services/tauri/types'
import { editorText, useFileDrafts } from '../files/drafts'
import { documentHash, matchAnchor, reviewLocation } from './anchors'

type Document = { doc: Text, hash: string | undefined }

async function readDocument(entry: AgentReviewComment, path: string): Promise<Document | null> {
  let content: string
  try {
    if (entry.source === 'editor') {
      const draft = useFileDrafts.getState().get(JSON.stringify([entry.repositoryId, path]))
      if (draft) content = draft.text
      else {
        const file = await api.previewFile(entry.repositoryId, path)
        if (file.kind !== 'text' || file.truncated) return null
        content = editorText(file.text)
      }
    } else {
      const kind = entry.diffType
      if (!kind) return null
      const originalPath = entry.diffSide === 'original' && kind === 'staged' && path === entry.filePath
        ? entry.originalPath : undefined
      let diff
      if (kind === 'commit') {
        if (!entry.baseCommit) return null
        const file: HistoryFile = { path, originalPath: entry.originalPath, status: 'M' }
        diff = await api.historyDiff(entry.repositoryId, entry.baseCommit, file)
      } else {
        diff = await api.diff(entry.repositoryId, { path, kind, originalPath })
      }
      if (diff.binary || diff.tooLarge) return null
      content = entry.diffSide === 'original' ? diff.before : diff.after
      // An empty side of a deletion or addition represents a missing file.
      if (!content) return null
    }
  } catch {
    return null
  }
  const doc = Text.of(content.split('\n'))
  return { doc, hash: await documentHash(doc) }
}

function updated(entry: AgentReviewComment, target: { path: string, startLine: number, endLine: number } | null) {
  const status = entry.status === 'resolved' ? 'resolved' : target ? entry.targetSessionId ? 'dispatched' : 'draft' : 'outdated'
  const path = target && target.path !== entry.filePath ? target.path : undefined
  const start = target && target.startLine !== entry.startLine ? target.startLine : undefined
  const end = target && target.endLine !== entry.endLine ? target.endLine : undefined
  if (entry.status === status && !!entry.stale === !target && entry.locationPath === path
    && entry.currentStartLine === start && entry.currentEndLine === end) return entry
  return { ...entry, status, stale: !target, locationPath: path, currentStartLine: start, currentEndLine: end,
  } satisfies AgentReviewComment
}

export async function refreshReviewLocations(entries: AgentReviewComment[], git: GitStatus | null) {
  const documents = new Map<string, Promise<Document | null>>()
  const committed = new Map<string, Promise<[string, string][]>>()
  const statusRenames = [...(git?.staged ?? []), ...(git?.unstaged ?? [])]
    .filter((entry) => !!entry.originalPath).map((entry) => [entry.originalPath!, entry.path] as const)
  const next: AgentReviewComment[] = []
  for (const entry of entries) {
    if (git && (entry.branch && entry.branch !== git.branch
      || !entry.branch && git.isDetachedHead && entry.diffType !== 'commit' && entry.baseCommit && entry.baseCommit !== git.head)) {
      next.push(updated(entry, null))
      continue
    }
    const candidates = new Set([entry.filePath, reviewLocation(entry).path])
    if (entry.diffType !== 'commit') {
      if (git?.head && entry.baseCommit && entry.baseCommit !== git.head) {
        let renames = committed.get(entry.baseCommit)
        if (!renames) {
          renames = agentReviewApi.renames(entry.repositoryId, entry.baseCommit, git.head).catch(() => [])
          committed.set(entry.baseCommit, renames)
        }
        for (const [from, to] of await renames) if (candidates.has(from)) candidates.add(to)
      }
      for (const [from, to] of statusRenames) if (candidates.has(from)) candidates.add(to)
    }
    let target: { path: string, startLine: number, endLine: number } | null = null
    for (const path of candidates) {
      const key = JSON.stringify([path, entry.source, entry.diffType, entry.diffSide,
        entry.diffType === 'commit' ? entry.baseCommit : undefined, entry.originalPath])
      let document = documents.get(key)
      if (!document) {
        document = readDocument(entry, path)
        documents.set(key, document)
        const earliest = documents.keys().next().value
        if (documents.size > 12 && earliest !== undefined) documents.delete(earliest)
      }
      const content = await document
      const found = content && matchAnchor(content.doc, entry, content.hash)
      if (!found) continue
      if (target) { target = null; break }
      target = { path, ...found }
    }
    next.push(updated(entry, target))
  }
  return next
}
