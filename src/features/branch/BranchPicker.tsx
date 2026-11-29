import * as Popover from '@radix-ui/react-popover'
import { ask } from '@tauri-apps/plugin-dialog'
import { Check, GitBranch, GitFork, Pencil, Plus, Search, Trash2 } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { api } from '../../services/tauri/client'
import type { Branch, GitViewProps } from '../../services/tauri/types'
import { GitActionDialog } from './GitActionDialog'

type BranchEdit = { kind: 'create' } | { kind: 'rename'; branch: string }

export function BranchPicker({ repository, status, busy, onOperation, onError }: GitViewProps) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const [branches, setBranches] = useState<Branch[]>([])
  const [loading, setLoading] = useState(false)
  const [edit, setEdit] = useState<BranchEdit | null>(null)
  const [name, setName] = useState('')
  const errorHandler = useRef(onError)

  useEffect(() => { errorHandler.current = onError }, [onError])

  useEffect(() => {
    if (!open) return
    let active = true
    setLoading(true)
    void api.branches(repository.id).then((value) => {
      if (active) setBranches(value)
    }).catch((error) => {
      if (active) errorHandler.current(String(error))
    }).finally(() => {
      if (active) setLoading(false)
    })
    return () => { active = false }
  }, [open, repository.id, status?.revision])

  const filtered = branches.filter((branch) => branch.name.toLowerCase().includes(query.trim().toLowerCase()))
  const current = status?.isDetachedHead ? 'Detached HEAD' : status?.branch ?? 'Branches'

  function beginEdit(next: BranchEdit) {
    setName(next.kind === 'rename' ? next.branch : '')
    setOpen(false)
    setEdit(next)
  }

  async function removeBranch(branch: string) {
    setOpen(false)
    const accepted = await ask(`Delete local branch “${branch}”? Git will keep branches with unmerged commits.`, {
      title: 'Delete branch',
      kind: 'warning',
    })
    if (accepted) await onOperation({ type: 'deleteBranch', name: branch })
  }

  async function saveBranch() {
    if (!edit || !name.trim()) return
    const operation = edit.kind === 'create'
      ? { type: 'createBranch' as const, name: name.trim() }
      : { type: 'renameBranch' as const, name: edit.branch, newName: name.trim() }
    if (await onOperation(operation)) setEdit(null)
  }

  return (
    <>
      <Popover.Root open={open} onOpenChange={(next) => {
        setOpen(next)
        if (next) setQuery('')
      }}>
        <Popover.Trigger asChild>
          <button type="button" className="gw-status__button gw-status__branch" title="Switch branch" aria-label={`Branches, current ${current}`} disabled={busy}>
            <GitBranch size={14} />
            <span className="gw-status__branch-text">{current}</span>
          </button>
        </Popover.Trigger>
        <Popover.Portal>
          <Popover.Content className="gw-branches" side="top" align="start" sideOffset={8}>
            <label className="gw-branches__search">
              <Search size={15} aria-hidden />
              <input
                value={query}
                onChange={(event) => setQuery(event.currentTarget.value)}
                aria-label="Search branches"
                placeholder="Search branches"
                autoComplete="off"
                spellCheck={false}
              />
            </label>
            <button type="button" className="gw-branches__new" disabled={busy} onClick={() => beginEdit({ kind: 'create' })}>
              <Plus size={14} /> Create branch
            </button>
            <div className="gw-branches__list">
              {loading && branches.length === 0 ? <p role="status">Reading branches…</p> : null}
              {!loading && !filtered.length ? <p>No branches found</p> : null}
              {[false, true].map((remote) => {
                const group = filtered.filter((branch) => branch.remote === remote)
                if (!group.length) return null
                return (
                  <section key={String(remote)} aria-label={remote ? 'Remote branches' : 'Local branches'}>
                    <h3>{remote ? 'Remote' : 'Local'}</h3>
                    {group.map((branch) => (
                      <div key={branch.name} className="gw-branches__row">
                        <button
                          type="button"
                          className="gw-branches__switch"
                          aria-current={branch.current || undefined}
                          disabled={busy || branch.current}
                          title={branch.name}
                          onClick={() => {
                            setOpen(false)
                            void onOperation({ type: 'switchBranch', name: branch.name, remote: branch.remote })
                          }}
                        >
                          {branch.current ? <Check size={14} /> : branch.remote ? <GitFork size={14} /> : <GitBranch size={14} />}
                          <span>{branch.name}</span>
                        </button>
                        {!branch.remote && (
                          <div className="gw-branches__row-actions">
                            <button type="button" className="gw-git-icon" aria-label={`Rename ${branch.name}`} title="Rename branch" disabled={busy} onClick={() => beginEdit({ kind: 'rename', branch: branch.name })}><Pencil size={13} /></button>
                            {!branch.current && (
                              <button type="button" className="gw-git-icon" aria-label={`Delete ${branch.name}`} title="Delete branch" disabled={busy} onClick={() => void removeBranch(branch.name).catch((error) => onError(String(error)))}><Trash2 size={13} /></button>
                            )}
                          </div>
                        )}
                      </div>
                    ))}
                  </section>
                )
              })}
            </div>
          </Popover.Content>
        </Popover.Portal>
      </Popover.Root>
      <GitActionDialog
        open={Boolean(edit)}
        onClose={() => setEdit(null)}
        title={edit?.kind === 'rename' ? 'Rename branch' : 'Create branch'}
        description={edit?.kind === 'rename' ? `Rename the local branch “${edit.branch}”.` : 'Create a local branch and switch to it.'}
        action={edit?.kind === 'rename' ? 'Rename' : 'Create branch'}
        onSubmit={() => void saveBranch()}
        disabled={busy || !name.trim() || (edit?.kind === 'rename' && name.trim() === edit.branch)}
      >
        <label>
          Branch name
          <input value={name} onChange={(event) => setName(event.currentTarget.value)} placeholder="feature/my-branch" autoComplete="off" spellCheck={false} />
        </label>
      </GitActionDialog>
    </>
  )
}
