import * as Dialog from '@radix-ui/react-dialog'
import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { ask, open } from '@tauri-apps/plugin-dialog'
import { Archive, GitFork, MoreHorizontal, RefreshCw, X } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { IconButton } from '../../components/ui/IconButton'
import { api, errorMessage } from '../../services/tauri/client'
import type { Repository, StashAction, StashEntry, WorktreeEntry } from '../../services/tauri/types'
import './git-management.css'

interface Props {
  repository: Repository
  revision?: number
  busy: boolean
  onError: (message: string) => void
  onNotice: (message: string) => void
  onOpenWorktree: (path: string) => Promise<void>
  runMutation: (task: () => Promise<void>) => Promise<boolean>
  registeredPaths: string[]
}

interface PanelProps extends Props {
  onClose: () => void
}

type ListState<T> = { items: T[]; status: 'loading' | 'ready' | 'error'; error?: string }

function useList<T>(fetch: (id: string) => Promise<T[]>, id: string, revision: number | undefined) {
  const [generation, setGeneration] = useState(0)
  const [state, setState] = useState<ListState<T>>({ items: [], status: 'loading' })

  useEffect(() => {
    let displayed = true
    fetch(id).then((items) => {
      if (displayed) setState({ items, status: 'ready' })
    }).catch((error: unknown) => {
      if (displayed) setState({ items: [], status: 'error', error: errorMessage(error) })
    })
    return () => { displayed = false }
  }, [fetch, generation, id, revision])

  return { ...state, reload: () => setGeneration((value) => value + 1) }
}

function ListFeedback({ list, empty }: { list: ListState<unknown>; empty: string }) {
  if (list.status === 'loading') return <p role="status" className="muted">Loading…</p>
  if (list.status === 'error') return <p role="alert" className="negative">{list.error}</p>
  return list.items.length === 0 ? <p className="muted">{empty}</p> : null
}

function ManagementDialog({ title, path, onClose, onRestoreFocus, children }: {
  title: string
  path: string
  onClose: () => void
  onRestoreFocus: (event: Event) => void
  children: ReactNode
}) {
  return (
    <Dialog.Root open onOpenChange={(open) => { if (!open) onClose() }}>
      <Dialog.Portal>
        <Dialog.Overlay className="workspace-overlay" />
        <Dialog.Content className="workspace-dialog git-management-dialog" onCloseAutoFocus={onRestoreFocus}>
          <div className="dialog-heading">
            <Dialog.Title>{title}</Dialog.Title>
            <Dialog.Close asChild><IconButton label="Close"><X size={16} /></IconButton></Dialog.Close>
          </div>
          <Dialog.Description className="muted git-management-path">{path}</Dialog.Description>
          {children}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}

function StashPanel({ repository, revision, busy, onError, onNotice, runMutation }: PanelProps) {
  const list = useList(api.stashes, repository.id, revision)
  const [message, setMessage] = useState('')
  const [includeUntracked, setIncludeUntracked] = useState(false)
  const [restoreIndex, setRestoreIndex] = useState(false)
  const [confirming, setConfirming] = useState(false)
  const disabled = busy || confirming

  async function change(action: StashAction) {
    const succeeded = await runMutation(() => api.stashChange(repository.id, action))
    list.reload()
    return succeeded
  }

  async function create() {
    const trimmed = message.trim()
    if (await change({ type: 'create', ...(trimmed ? { message: trimmed } : {}), includeUntracked })) {
      setMessage('')
    }
  }

  async function operate(entry: StashEntry, action: 'apply' | 'pop' | 'drop') {
    const identity = { selector: entry.selector, hash: entry.hash }
    if (action === 'drop') {
      setConfirming(true)
      try {
        if (!await ask(`Drop ${entry.selector} “${entry.message}”?`, {
          title: 'Drop stash',
          kind: 'warning',
        })) return
        if (await change({ type: action, ...identity })) onNotice('Stash dropped')
      } finally {
        setConfirming(false)
      }
    } else {
      if (await change({ type: action, ...identity, restoreIndex })) {
        onNotice(action === 'apply' ? 'Stash applied' : 'Stash popped')
      }
    }
  }

  return (
    <div className="git-management-body">
      <form onSubmit={(event) => {
        event.preventDefault()
        if (!disabled) void create().catch((error) => onError(errorMessage(error)))
      }}>
        <label>Stash message (optional)
          <input value={message} onChange={(event) => setMessage(event.currentTarget.value)} disabled={disabled} />
        </label>
        <div className="git-management-form-line">
          <label><input type="checkbox" checked={includeUntracked} onChange={(event) => setIncludeUntracked(event.currentTarget.checked)} disabled={disabled} /> Include untracked files</label>
          <button type="submit" className="primary-button" disabled={disabled}>Create stash</button>
        </div>
      </form>

      <section className="git-management-list" aria-label="Saved stashes">
        <div className="git-management-form-line">
          <label><input type="checkbox" checked={restoreIndex} onChange={(event) => setRestoreIndex(event.currentTarget.checked)} disabled={disabled} /> Restore staged changes to index</label>
          <IconButton label="Refresh stashes" disabled={disabled} onClick={list.reload}><RefreshCw size={14} /></IconButton>
        </div>
        <ListFeedback list={list} empty="No stashes saved." />
        <ul>
          {list.items.map((entry) => (
            <li key={`${entry.selector}-${entry.hash}`}>
              <div className="git-management-item">
                <span className="git-management-name">{entry.message}</span>
                <code className="muted">{entry.selector} · {entry.hash.slice(0, 8)}</code>
              </div>
              <div className="git-management-actions">
                {(['Apply', 'Pop', 'Drop'] as const).map((label) => (
                  <button
                    key={label}
                    type="button"
                    className={`normal-button${label === 'Drop' ? ' negative' : ''}`}
                    aria-label={`${label} ${entry.selector}`}
                    disabled={disabled}
                    onClick={() => void operate(entry, label === 'Apply' ? 'apply' : label === 'Pop' ? 'pop' : 'drop')
                      .catch((error) => onError(errorMessage(error)))}
                  >{label}</button>
                ))}
              </div>
            </li>
          ))}
        </ul>
      </section>
    </div>
  )
}

function removalReason(entry: WorktreeEntry, registered: boolean) {
  if (entry.main) return 'Main worktree'
  if (entry.current) return 'Current worktree'
  if (registered) return 'Close this project before removing its worktree'
  if (entry.locked) return 'Locked by Git'
  if (entry.prunable) return 'Missing worktree'
  if (entry.dirty === null) return 'Worktree status unavailable'
  if (entry.dirty) return 'Contains local files or changes'
  return undefined
}

function WorktreePanel({ repository, revision, busy, onError, onNotice, onOpenWorktree, onClose, runMutation, registeredPaths }: PanelProps) {
  const list = useList(api.worktrees, repository.id, revision)
  const branches = useList(api.branches, repository.id, revision)
  const [parent, setParent] = useState<string>()
  const [folder, setFolder] = useState('')
  const [mode, setMode] = useState<'existing' | 'new' | 'detached'>('new')
  const [newBranch, setNewBranch] = useState('')
  const [existingBranch, setExistingBranch] = useState('')
  const [selecting, setSelecting] = useState(false)
  const disabled = busy || selecting
  const branch = mode === 'new' ? newBranch.trim() : mode === 'existing' ? existingBranch : null
  const canCreate = Boolean(parent && folder && (mode === 'detached' || branch))

  async function chooseParent() {
    setSelecting(true)
    try {
      const picked = await open({ directory: true, multiple: false, title: 'Choose worktree parent folder' })
      if (typeof picked === 'string') setParent(picked)
    } finally {
      setSelecting(false)
    }
  }

  async function create() {
    if (!parent) return
    const succeeded = await runMutation(async () => {
      await api.worktreeCreate(repository.id, parent, folder, branch, mode === 'new')
    })
    if (succeeded) {
      setFolder('')
      setNewBranch('')
      setExistingBranch('')
      onNotice('Worktree created')
      branches.reload()
    }
    list.reload()
  }

  async function remove(entry: WorktreeEntry) {
    setSelecting(true)
    try {
      if (!await ask(`Remove the worktree at “${entry.path}”?`, {
        title: 'Remove worktree',
        kind: 'warning',
      })) return
      if (await runMutation(() => api.worktreeRemove(repository.id, entry.path))) onNotice('Worktree removed')
      list.reload()
    } finally {
      setSelecting(false)
    }
  }

  async function openProject(path: string) {
    setSelecting(true)
    try {
      await onOpenWorktree(path)
      onClose()
    } finally {
      setSelecting(false)
    }
  }

  return (
    <div className="git-management-body">
      <section className="git-management-list" aria-label="Repository worktrees">
        <div className="git-management-form-line">
          <h3>Repository worktrees</h3>
          <IconButton label="Refresh worktrees" disabled={disabled} onClick={() => { list.reload(); branches.reload() }}><RefreshCw size={14} /></IconButton>
        </div>
        <ListFeedback list={list} empty="No worktrees found." />
        <ul>
          {list.items.map((entry) => {
            const registered = registeredPaths.includes(entry.path)
            const reason = removalReason(entry, registered)
            return (
              <li key={entry.path}>
                <div className="git-management-item">
                  <span className="git-management-name git-management-path">{entry.path}</span>
                  <span className={entry.dirty ? 'warning' : 'muted'}>{entry.branch ?? 'Detached HEAD'}{reason && ` · ${reason}`}</span>
                </div>
                <div className="git-management-actions">
                  <button
                    type="button"
                    className="normal-button"
                    aria-label={`Open folder ${entry.path}`}
                    disabled={disabled || entry.prunable}
                    onClick={() => void api.worktreeOpen(repository.id, entry.path).catch((error) => onError(errorMessage(error)))}
                  >Open folder</button>
                  <button
                    type="button"
                    className="normal-button"
                    aria-label={`Open project ${entry.path}`}
                    disabled={disabled || entry.current || entry.prunable || entry.dirty === null}
                    onClick={() => void openProject(entry.path).catch((error) => onError(errorMessage(error)))}
                  >{registered ? 'Open project' : 'Open as project'}</button>
                  <button
                    type="button"
                    className="normal-button negative"
                    aria-label={`Remove ${entry.path}`}
                    title={reason}
                    disabled={disabled || Boolean(reason)}
                    onClick={() => void remove(entry).catch((error) => onError(errorMessage(error)))}
                  >Remove</button>
                </div>
              </li>
            )
          })}
        </ul>
      </section>

      <form className="git-management-create" aria-label="Create worktree" onSubmit={(event) => {
        event.preventDefault()
        if (!disabled && canCreate) void create().catch((error) => onError(errorMessage(error)))
      }}>
        <h3>Create worktree</h3>
        <div className="git-management-folder">
          <div className="git-management-path muted">{parent ?? 'Parent folder'}</div>
          <button type="button" className="normal-button" disabled={disabled} onClick={() => void chooseParent().catch((error) => onError(errorMessage(error)))}>Choose folder…</button>
        </div>
        <div className="git-management-fields">
          <label>Worktree folder
            <input value={folder} onChange={(event) => setFolder(event.currentTarget.value)} disabled={disabled} required />
          </label>
          <label>Checkout
            <select value={mode} disabled={disabled} onChange={(event) => {
              const mode = event.currentTarget.value
              if (mode === 'existing' || mode === 'new' || mode === 'detached') setMode(mode)
            }}>
              <option value="new">New branch</option>
              <option value="existing">Existing local branch</option>
              <option value="detached">Current commit (detached)</option>
            </select>
          </label>
        </div>
        {mode === 'new' && <label>New branch name
          <input value={newBranch} onChange={(event) => setNewBranch(event.currentTarget.value)} disabled={disabled} required />
        </label>}
        {mode === 'existing' && <label>Local branch
          <select value={existingBranch} onChange={(event) => setExistingBranch(event.currentTarget.value)} disabled={disabled} required>
            <option value="">{branches.status === 'loading' ? 'Loading branches…' : 'Select a branch'}</option>
            {branches.items.filter((branch) => !branch.remote).map((branch) => (
              <option key={branch.name} value={branch.name} disabled={list.items.some((entry) => entry.branch === branch.name)}>
                {branch.name}
              </option>
            ))}
          </select>
          {branches.status === 'error' && <span role="alert" className="negative">{branches.error}</span>}
        </label>}
        <div className="dialog-actions">
          <button type="submit" className="primary-button" disabled={disabled || !canCreate}>Create worktree</button>
        </div>
      </form>
    </div>
  )
}

export function GitManagement(props: Props) {
  const [view, setView] = useState<'stash' | 'worktree' | null>(null)
  const trigger = useRef<HTMLButtonElement>(null)
  const openingDialog = useRef(false)
  const onClose = () => setView(null)

  return (
    <>
      <Dropdown.Root>
        <Dropdown.Trigger asChild>
          <button
            ref={trigger}
            type="button"
            className="gw-git-icon"
            aria-label="Manage stash and worktrees"
            title="Manage stash and worktrees"
            disabled={props.busy}
          ><MoreHorizontal size={16} /></button>
        </Dropdown.Trigger>
        <Dropdown.Portal>
          <Dropdown.Content className="gw-git-menu" align="end" sideOffset={4} onCloseAutoFocus={(event) => {
            if (openingDialog.current) {
              event.preventDefault()
              openingDialog.current = false
            }
          }}>
            <Dropdown.Item className="gw-git-item" onSelect={() => { openingDialog.current = true; setView('stash') }}><Archive size={14} /> Stashes</Dropdown.Item>
            <Dropdown.Item className="gw-git-item" onSelect={() => { openingDialog.current = true; setView('worktree') }}><GitFork size={14} /> Worktrees</Dropdown.Item>
          </Dropdown.Content>
        </Dropdown.Portal>
      </Dropdown.Root>
      {view && (
        <ManagementDialog
          title={view === 'stash' ? 'Stashes' : 'Worktrees'}
          path={props.repository.rootPath}
          onClose={onClose}
          onRestoreFocus={(event) => { event.preventDefault(); trigger.current?.focus() }}
        >
          {view === 'stash'
            ? <StashPanel key={props.repository.id} {...props} onClose={onClose} />
            : <WorktreePanel key={props.repository.id} {...props} onClose={onClose} />}
        </ManagementDialog>
      )}
    </>
  )
}
