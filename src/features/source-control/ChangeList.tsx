import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { useVirtualizer } from '@tanstack/react-virtual'
import { ask } from '@tauri-apps/plugin-dialog'
import {
  ChevronDown, ChevronRight, Copy, Ellipsis, ExternalLink, FileCode2, FilePenLine,
  FolderOpen, Minus, Plus, RotateCcw,
} from 'lucide-react'
import { useMemo, useRef, useState } from 'react'
import { api } from '../../services/tauri/client'
import type { GitViewProps } from '../../services/tauri/types'
import { copyText } from './clipboard'
import { buildChangeGroups, selectionMatches, type ChangeGroup, type ChangeRow } from './changes'

const statusNames: Record<string, string> = {
  M: 'Modified',
  A: 'Added',
  D: 'Deleted',
  R: 'Renamed',
  C: 'Copied',
  T: 'Type changed',
  U: 'Untracked',
  '!': 'Conflict',
}

type ListRow =
  | { key: string; group: ChangeGroup }
  | { key: string; change: ChangeRow }

export type ChangeListProps = GitViewProps & { onOpenFile?: (path: string) => void }

export function ChangeList(props: ChangeListProps) {
  const { repository, status, selection, separateUntracked, busy, onSelect, onOpenFile, onOperation, onError } = props
  const [collapsed, setCollapsed] = useState<Partial<Record<ChangeGroup['id'], boolean>>>({})
  const scroller = useRef<HTMLDivElement>(null)
  const groups = useMemo(() => buildChangeGroups(status, separateUntracked), [status, separateUntracked])
  const listRows = useMemo(() => groups.flatMap<ListRow>((group) => [
    { key: group.id, group },
    ...(collapsed[group.id] ? [] : group.rows.map((change) => ({
      key: JSON.stringify([change.selection.kind, change.selection.path]),
      change,
    }))),
  ]), [groups, collapsed])
  const virtualizer = useVirtualizer({
    count: listRows.length,
    getScrollElement: () => scroller.current,
    getItemKey: (index) => listRows[index].key,
    estimateSize: (index) => 'group' in listRows[index] ? 32 : 28,
    overscan: 10,
  })

  async function discard(path: string) {
    const accepted = await ask(`Discard the working tree changes in “${path}”? This cannot be undone.`, {
      title: 'Discard changes',
      kind: 'warning',
    })
    if (accepted) await onOperation({ type: 'discard', path })
  }

  function renderFile({ selection: file, code, presentInWorktree }: ChangeRow) {
    const { path, originalPath, kind } = file
    const slash = path.lastIndexOf('/')
    const name = path.slice(slash + 1)
    const directory = slash >= 0 ? path.slice(0, slash) : ''
    const selected = selectionMatches(selection, file)
    const staged = kind === 'staged'
    const stageLabel = staged ? 'Unstage file' : 'Stage file'
    const openFile = presentInWorktree && onOpenFile ? () => onOpenFile(path) : undefined
    const apply = () => onOperation({ type: staged ? 'unstage' : 'stage', path, originalPath })
    const invoke = (action: () => Promise<unknown>) => { void action().catch((error) => onError(String(error))) }

    return (
      <div className="gw-changes__file" data-selected={selected || undefined}>
        <button
          type="button"
          className="gw-changes__select"
          title={originalPath ? `${originalPath} → ${path}` : path}
          aria-label={`${path}, ${staged ? 'staged ' : ''}${statusNames[code] ?? code}`}
          aria-pressed={selected}
          onClick={(event) => { if (!openFile || event.detail < 2) onSelect(file) }}
          onDoubleClick={openFile}
        >
          <FileCode2 size={14} className="gw-changes__file-icon" aria-hidden />
          <span className="gw-changes__filename">{name}</span>
          {directory && <span className="gw-changes__directory">{directory}</span>}
        </button>
        <div className="gw-changes__file-actions">
          <button type="button" className="gw-git-icon" aria-label={`${stageLabel} ${path}`} title={stageLabel} disabled={busy} onClick={() => void apply()}>
            {staged ? <Minus size={14} /> : <Plus size={14} />}
          </button>
          <Dropdown.Root>
            <Dropdown.Trigger asChild>
              <button type="button" className="gw-git-icon" aria-label={`File actions for ${path}`} title="File actions"><Ellipsis size={15} /></button>
            </Dropdown.Trigger>
            <Dropdown.Portal>
              <Dropdown.Content className="gw-git-menu" align="end" sideOffset={4}>
                <Dropdown.Item className="gw-git-item" onSelect={() => onSelect(file)}><FileCode2 size={14} /> Open Diff</Dropdown.Item>
                {openFile && <Dropdown.Item className="gw-git-item" onSelect={openFile}><FilePenLine size={14} /> Open in File Explorer</Dropdown.Item>}
                <Dropdown.Item className="gw-git-item" disabled={busy} onSelect={() => void apply()}>
                  {staged ? <Minus size={14} /> : <Plus size={14} />} {stageLabel}
                </Dropdown.Item>
                <Dropdown.Separator className="gw-git-menu-line" />
                <Dropdown.Item className="gw-git-item" onSelect={() => invoke(() => copyText(path))}><Copy size={14} /> Copy Relative Path</Dropdown.Item>
                <Dropdown.Item className="gw-git-item" onSelect={() => invoke(() => api.openFile(repository.id, path, true))}><FolderOpen size={14} /> Reveal in File Manager</Dropdown.Item>
                {code !== 'D' && <Dropdown.Item className="gw-git-item" onSelect={() => invoke(() => api.openFile(repository.id, path, false))}><ExternalLink size={14} /> Open in External Editor</Dropdown.Item>}
                {(kind === 'unstaged' || kind === 'untracked') && (
                  <>
                    <Dropdown.Separator className="gw-git-menu-line" />
                    <Dropdown.Item className="gw-git-item gw-git-item--danger" disabled={busy} onSelect={() => invoke(() => discard(path))}><RotateCcw size={14} /> Discard Changes</Dropdown.Item>
                  </>
                )}
              </Dropdown.Content>
            </Dropdown.Portal>
          </Dropdown.Root>
        </div>
        <span className="gw-changes__flag" data-code={code} title={statusNames[code] ?? 'Changed'} aria-hidden>{code}</span>
      </div>
    )
  }

  function renderGroup(group: ChangeGroup) {
    const staged = group.id === 'staged'
    const canApplyAll = staged || group.id === 'changes' || group.id === 'untracked'
    const action = staged ? 'Unstage all' : 'Stage all changes'
    return (
      <div className="gw-changes__group">
        <button
          type="button"
          className="gw-changes__group-toggle"
          aria-expanded={!collapsed[group.id]}
          onClick={() => setCollapsed((previous) => ({ ...previous, [group.id]: !previous[group.id] }))}
        >
          {collapsed[group.id] ? <ChevronRight size={14} /> : <ChevronDown size={14} />}
          <span>{group.title}</span>
          <span className="gw-changes__count">{group.rows.length}</span>
        </button>
        {canApplyAll && (
          <button type="button" className="gw-git-icon" title={action} aria-label={action} disabled={busy} onClick={() => void onOperation({ type: staged ? 'unstageAll' : 'stageAll' })}>
            {staged ? <Minus size={14} /> : <Plus size={14} />}
          </button>
        )}
      </div>
    )
  }

  if (!listRows.length) {
    return (
      <div className="gw-changes__empty" role="status">
        {status ? 'Working tree clean' : 'Reading repository status…'}
      </div>
    )
  }

  return (
    <div ref={scroller} className="gw-changes__scroll" aria-label="Changed files">
      <div className="gw-changes__virtual" style={{ height: virtualizer.getTotalSize() }}>
        {virtualizer.getVirtualItems().map((item) => {
          const row = listRows[item.index]
          return (
            <div key={row.key} className="gw-changes__row" style={{ height: item.size, transform: `translateY(${item.start}px)` }}>
              {'group' in row ? renderGroup(row.group) : renderFile(row.change)}
            </div>
          )
        })}
      </div>
    </div>
  )
}
