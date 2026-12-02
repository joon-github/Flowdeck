import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { ask } from '@tauri-apps/plugin-dialog'
import { Check, ChevronDown, GitCommitHorizontal, History, RefreshCw } from 'lucide-react'
import { CommitMessageControls } from '../ai/CommitMessageControls'
import { useRef } from 'react'
import type { ReactNode } from 'react'
import { GitStateBanner } from '../branch/GitStateBanner'
import { SyncActions } from '../branch/SyncActions'
import { ChangeList } from './ChangeList'
import type { ChangeListProps } from './ChangeList'
import './source-control.css'

export function SourceControl(props: ChangeListProps & { management?: ReactNode }) {
  const {
    repository, status, commitMessage, busy, onCommitMessage, onOperation, onRefresh, onError,
  } = props
  const textarea = useRef<HTMLTextAreaElement>(null)
  const hasConflicts = Boolean(status?.conflicts.length)
  const canCommit = Boolean(!busy && status?.staged.length && commitMessage.trim() && !hasConflicts)
  const hasChanges = Boolean(status?.staged.length || status?.unstaged.length || status?.untracked.length)
  const canAmend = Boolean(!busy && status && !status.isUnborn && commitMessage.trim() && !hasConflicts)

  async function commit({ amend = false, push = false, all = false } = {}) {
    if (busy || !commitMessage.trim() || hasConflicts) return
    if (amend && !await ask('Replace the latest commit with the current message and staged changes?', {
      title: 'Amend commit',
      kind: 'warning',
    })) return

    const result = await onOperation({ type: 'commit', message: commitMessage, amend, push, all })
    if (result?.committed) onCommitMessage('')
  }

  async function loadPreviousMessage() {
    const result = await onOperation({ type: 'previousMessage' })
    if (!result) return
    onCommitMessage(result.message)
    textarea.current?.focus()
  }

  function commitAction(options?: Parameters<typeof commit>[0]) {
    void commit(options).catch((error) => onError(String(error)))
  }

  return (
    <aside className="gw-source" aria-label="Source control">
      <div className="gw-source__heading" data-workspace-dock-header="sidebar">
        <h2>Source Control</h2>
        <div className="gw-source__header-actions">
          {props.management}
          <button type="button" className="gw-git-icon" aria-label="Refresh Git status" title="Refresh Git status" onClick={onRefresh} disabled={busy}>
            <RefreshCw size={15} className={busy ? 'gw-git-spinning' : undefined} />
          </button>
        </div>
      </div>
      <SyncActions {...props} />
      <GitStateBanner {...props} />
      <form className="gw-source__commit" onSubmit={(event) => {
        event.preventDefault()
        if (canCommit) commitAction()
      }}>
        <div className="gw-source__message">
        <textarea
          ref={textarea}
          aria-label="Commit message"
          placeholder="Commit message"
          spellCheck={false}
          disabled={busy}
          value={commitMessage}
          onChange={(event) => onCommitMessage(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && (event.metaKey || event.ctrlKey) && !event.nativeEvent.isComposing && canCommit) {
              event.preventDefault()
              commitAction()
            }
          }}
        />
        <CommitMessageControls
          repositoryId={repository.id}
          rootPath={repository.rootPath}
          commitMessage={commitMessage}
          onCommitMessage={onCommitMessage}
          staged={Boolean(status?.staged.length)}
          hasChanges={hasChanges}
          conflicts={hasConflicts}
          onError={onError}
        />
        </div>
        <div className="gw-source__commit-buttons">
          <button
            type="submit"
            className="gw-source__commit-primary"
            disabled={!canCommit}
            title="Commit staged changes (⌘/Ctrl+Enter)"
          >
            <Check size={15} /> Commit
          </button>
          <Dropdown.Root>
            <Dropdown.Trigger asChild>
              <button type="button" className="gw-source__commit-menu" aria-label="Commit actions" title="Commit actions" disabled={busy}>
                <ChevronDown size={15} />
              </button>
            </Dropdown.Trigger>
            <Dropdown.Portal>
              <Dropdown.Content className="gw-git-menu" align="end" sideOffset={4}>
                <Dropdown.Item className="gw-git-item" disabled={!canCommit || !status?.upstream} onSelect={() => commitAction({ push: true })}>
                  <GitCommitHorizontal size={14} /> Commit &amp; Push
                </Dropdown.Item>
                <Dropdown.Item className="gw-git-item" disabled={!hasChanges || !commitMessage.trim() || hasConflicts} onSelect={() => commitAction({ all: true })}>
                  <GitCommitHorizontal size={14} /> Commit All Changes
                </Dropdown.Item>
                <Dropdown.Item className="gw-git-item" disabled={!canAmend} onSelect={() => commitAction({ amend: true })}>
                  <GitCommitHorizontal size={14} /> Amend Commit
                </Dropdown.Item>
                <Dropdown.Separator className="gw-git-menu-line" />
                <Dropdown.Item className="gw-git-item" disabled={!status || status.isUnborn} onSelect={() => void loadPreviousMessage()}>
                  <History size={14} /> Load Previous Message
                </Dropdown.Item>
              </Dropdown.Content>
            </Dropdown.Portal>
          </Dropdown.Root>
        </div>
        {hasConflicts && <p className="gw-source__hint">Resolve merge conflicts before committing.</p>}
      </form>
      <ChangeList key={repository.id} {...props} />
    </aside>
  )
}
