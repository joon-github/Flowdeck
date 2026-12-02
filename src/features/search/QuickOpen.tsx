import * as Dialog from '@radix-ui/react-dialog'
import { File, Search } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { KeyboardEvent } from 'react'
import { searchFiles } from './fuzzy'
import type { FuzzyMatch } from './fuzzy'
import { Highlight } from './Highlight'
import { useRepositoryFiles } from './useRepositoryFiles'
import './search.css'

const recentLimit = 8
const recentKey = (repositoryId: string) => `flowdeck-recent-files:${repositoryId}`

function readRecent(repositoryId: string): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(recentKey(repositoryId)) ?? '[]')
    return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === 'string').slice(0, recentLimit) : []
  } catch {
    return []
  }
}

function rememberRecent(repositoryId: string, path: string) {
  try {
    const next = [path, ...readRecent(repositoryId).filter((entry) => entry !== path)].slice(0, recentLimit)
    localStorage.setItem(recentKey(repositoryId), JSON.stringify(next))
  } catch {
    // Recent files are a convenience; ignore unavailable storage.
  }
}

interface Props {
  repositoryId: string
  open: boolean
  onOpenChange: (open: boolean) => void
  onSelect: (path: string) => void
}

export function QuickOpen({ repositoryId, open, onOpenChange, onSelect }: Props) {
  const { paths, error } = useRepositoryFiles(repositoryId, open)
  const [query, setQuery] = useState('')
  const [active, setActive] = useState(0)
  const list = useRef<HTMLUListElement>(null)

  useEffect(() => {
    if (!open) return
    setQuery('')
    setActive(0)
  }, [open, repositoryId])

  const results = useMemo<FuzzyMatch[]>(() => {
    if (!paths) return []
    if (query.trim()) return searchFiles(paths, query)
    const known = new Set(paths)
    return readRecent(repositoryId).filter((path) => known.has(path)).map((path) => ({ path, score: 0, positions: [] }))
  }, [paths, query, repositoryId])

  useEffect(() => {
    list.current?.querySelector('[aria-selected="true"]')?.scrollIntoView?.({ block: 'nearest' })
  }, [active, results])

  const choose = (path: string | undefined) => {
    if (!path) return
    rememberRecent(repositoryId, path)
    onOpenChange(false)
    onSelect(path)
  }

  const onKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return
    const step = event.key === 'ArrowDown' || (event.ctrlKey && event.key === 'n') ? 1
      : event.key === 'ArrowUp' || (event.ctrlKey && event.key === 'p') ? -1 : 0
    if (step && results.length) {
      event.preventDefault()
      setActive((index) => (index + step + results.length) % results.length)
    } else if (event.key === 'Enter') {
      event.preventDefault()
      choose(results[active]?.path)
    }
  }

  const status = error ? error
    : !paths ? '파일 목록을 불러오는 중…'
    : query.trim() && results.length === 0 ? '일치하는 파일이 없습니다.'
    : !query.trim() && results.length === 0 ? '파일 이름을 입력하세요.'
    : ''

  return (
    <Dialog.Root open={open} onOpenChange={onOpenChange}>
      <Dialog.Portal>
        <Dialog.Overlay className="quick-open-overlay" />
        <Dialog.Content className="quick-open" aria-describedby={undefined}
          onOpenAutoFocus={(event) => { event.preventDefault(); (event.currentTarget as HTMLElement).querySelector('input')?.focus() }}>
          <Dialog.Title className="sr-only">파일로 이동</Dialog.Title>
          <label className="quick-open-field">
            <Search size={15} aria-hidden="true" />
            <input role="combobox" aria-label="파일 이름" aria-expanded="true" aria-controls="quick-open-results"
              aria-activedescendant={results[active] ? `quick-open-${active}` : undefined}
              placeholder="파일 이름으로 이동 (예: hcon → HomeConsole.tsx)" value={query} autoComplete="off" spellCheck={false}
              onChange={(event) => { setQuery(event.target.value); setActive(0) }} onKeyDown={onKeyDown} />
          </label>
          {!query.trim() && results.length > 0 && <p className="quick-open-section">최근 연 파일</p>}
          <ul ref={list} id="quick-open-results" role="listbox" aria-label="파일" className="quick-open-results">
            {results.map((match, index) => {
              const slash = match.path.lastIndexOf('/') + 1
              return (
                <li key={match.path} id={`quick-open-${index}`} role="option" aria-selected={index === active}
                  onMouseMove={() => setActive(index)} onMouseDown={(event) => event.preventDefault()} onClick={() => choose(match.path)}>
                  <File size={14} aria-hidden="true" />
                  <span className="quick-open-name"><Highlight text={match.path.slice(slash)} positions={match.positions} offset={slash} /></span>
                  {slash > 0 && <span className="quick-open-dir"><Highlight text={match.path.slice(0, slash - 1)} positions={match.positions} offset={0} /></span>}
                </li>
              )
            })}
          </ul>
          {status && <p className="quick-open-status" role="status">{status}</p>}
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
