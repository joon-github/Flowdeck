import { ChevronLeft, ChevronRight } from 'lucide-react'
import { useState } from 'react'

const pageSize = 80

interface HunkLine {
  index: number
  change: 'added' | 'removed' | 'context' | 'marker'
  before?: number
  after?: number
  text: string
}

export interface DiffHunk {
  header: string
  lines: HunkLine[]
}

export function selectableHunks(patch: string): DiffHunk[] {
  let files = 0
  let hunk: DiffHunk | undefined
  let before = 0
  let after = 0
  const hunks: DiffHunk[] = []
  for (const line of patch.split('\n')) {
    if (line.startsWith('diff --git ') && ++files > 1) return []
    const range = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line)
    if (range) {
      before = Number(range[1])
      after = Number(range[2])
      hunk = { header: range[0], lines: [] }
      hunks.push(hunk)
      continue
    }
    if (!hunk) {
      const mode = /^(?:(?:new|deleted) file mode |(?:old|new) mode |index [^ ]+ )(\d{6})$/.exec(line)
      if (mode && !['100644', '100755'].includes(mode[1])) return []
      continue
    }
    const index = hunk.lines.length
    const text = line.slice(1)
    switch (line[0]) {
      case '+': hunk.lines.push({ index, text, change: 'added', after: after++ }); break
      case '-': hunk.lines.push({ index, text, change: 'removed', before: before++ }); break
      case ' ': hunk.lines.push({ index, text, change: 'context', before: before++, after: after++ }); break
      case '\\': hunk.lines.push({ index, text: text.trim(), change: 'marker' }); break
    }
  }
  return files === 1 ? hunks : []
}

export function PartialStaging({ disabled, hunks, id, onApply, staged }: {
  disabled: boolean
  hunks: DiffHunk[]
  id: string
  onApply: (hunk: number, lines?: number[]) => Promise<void>
  staged: boolean
}) {
  const [hunkIndex, setHunkIndex] = useState(0)
  const [selected, setSelected] = useState<Set<number>>(new Set())
  const [page, setPage] = useState(0)
  const [submitting, setSubmitting] = useState(false)
  const hunk = hunks[hunkIndex]
  const action = staged ? 'Unstage' : 'Stage'
  const busy = disabled || submitting
  const firstLine = page * pageSize
  const lastLine = Math.min(firstLine + pageSize, hunk.lines.length)

  function changeHunk(index: number) {
    setHunkIndex(index)
    setSelected(new Set())
    setPage(0)
  }

  function toggle(index: number) {
    setSelected((current) => {
      const next = new Set(current)
      if (next.has(index)) next.delete(index)
      else next.add(index)
      return next
    })
  }

  async function apply(lines?: number[]) {
    setSubmitting(true)
    try {
      await onApply(hunkIndex, lines)
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <section id={id} className="gw-partial" aria-label={`${action} changes`} aria-busy={busy}>
      <div className="gw-partial__toolbar">
        <select aria-label="Change hunk" value={hunkIndex} disabled={busy} onChange={(event) => changeHunk(Number(event.target.value))}>
          {hunks.map(({ header }, index) => <option key={index} value={index}>Hunk {index + 1}/{hunks.length}  {header}</option>)}
        </select>
        <div className="gw-partial__actions">
          <button type="button" className="normal-button" disabled={busy} onClick={() => void apply()}>{action} whole hunk</button>
          <button type="button" className="primary-button" disabled={busy || !selected.size} onClick={() => void apply([...selected].sort((a, b) => a - b))}>
            {action} selected lines{selected.size > 0 && <span className="gw-partial__count" aria-hidden>{selected.size}</span>}
          </button>
        </div>
      </div>
      <div className="gw-partial__lines">
        {hunk.lines.slice(firstLine, lastLine).map((line) => {
          const changed = line.change === 'added' || line.change === 'removed'
          const Row = changed ? 'label' : 'div'
          const marker = line.change === 'added' ? '+' : line.change === 'removed' ? '−' : ''
          const label = changed ? `${line.change === 'added' ? 'Added' : 'Removed'} line ${line.after ?? line.before}: ${line.text || '(empty)'}` : undefined
          return (
            <Row className="gw-partial__line" data-change={line.change} key={line.index}>
              <span className="gw-partial__check">
                {changed && <input type="checkbox" aria-label={label} checked={selected.has(line.index)} disabled={busy} onChange={() => toggle(line.index)} />}
              </span>
              <span className="gw-partial__line-number" aria-hidden>{line.before}</span>
              <span className="gw-partial__line-number" aria-hidden>{line.after}</span>
              <span className="gw-partial__marker" aria-hidden>{marker}</span>
              <code>{line.text}</code>
            </Row>
          )
        })}
      </div>
      {hunk.lines.length > pageSize && (
        <div className="gw-partial__pages">
          <span>Lines {firstLine + 1}–{lastLine} of {hunk.lines.length}</span>
          <button type="button" className="gw-git-icon" title="Previous lines" aria-label="Previous lines" disabled={busy || page === 0} onClick={() => setPage((current) => current - 1)}><ChevronLeft size={14} /></button>
          <button type="button" className="gw-git-icon" title="Next lines" aria-label="Next lines" disabled={busy || lastLine === hunk.lines.length} onClick={() => setPage((current) => current + 1)}><ChevronRight size={14} /></button>
        </div>
      )}
    </section>
  )
}
