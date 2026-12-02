import * as Popover from '@radix-ui/react-popover'
import { Check, ChevronDown, GitBranch, Search } from 'lucide-react'
import { useRef, useState } from 'react'
import type { KeyboardEvent } from 'react'

export interface BranchOption {
  key: string
  name: string
  hint?: string
}

export function PullBranchPicker({ label, caption, options, value, disabled, onSelect }: {
  label: string
  caption: string
  options: BranchOption[]
  value: BranchOption | undefined
  disabled: boolean
  onSelect: (key: string) => void
}) {
  const [open, setOpen] = useState(false)
  const [query, setQuery] = useState('')
  const search = useRef<HTMLInputElement>(null)
  const term = query.trim().toLowerCase()
  const matches = options.filter(({ name }) => name.toLowerCase().includes(term))

  function choose(key: string) {
    onSelect(key)
    setOpen(false)
  }

  function navigate(event: KeyboardEvent<HTMLDivElement>) {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'Enter' && event.target === search.current && matches[0]) {
      event.preventDefault()
      choose(matches[0].key)
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return
    const rows = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('button[data-branch-row]'))
    if (!rows.length) return
    event.preventDefault()
    const index = rows.findIndex((row) => row === document.activeElement)
    if (event.key === 'ArrowUp' && index === 0) {
      search.current?.focus()
    } else {
      const next = event.key === 'ArrowDown' ? Math.min(index + 1, rows.length - 1) : index < 0 ? rows.length - 1 : index - 1
      rows[next]?.focus()
    }
  }

  return (
    <Popover.Root open={open} onOpenChange={(next) => { setOpen(next); if (next) setQuery('') }}>
      <Popover.Trigger asChild>
        <button type="button" className="pr-branch-trigger" disabled={disabled}
          title={value?.name} aria-label={`${label} ${value?.name ?? '선택'}`}>
          <span>{caption}</span><strong className="truncate">{value?.name ?? '브랜치 선택'}</strong><ChevronDown size={14} aria-hidden />
        </button>
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="pr-branch-menu" aria-label={label} align="start" sideOffset={6}
          onOpenAutoFocus={(event) => { event.preventDefault(); search.current?.focus() }} onKeyDown={navigate}>
          <label className="pr-branch-search">
            <Search size={15} aria-hidden />
            <input ref={search} type="search" placeholder="브랜치 검색" aria-label={`${label} 검색`}
              value={query} autoComplete="off" spellCheck={false} onChange={(event) => setQuery(event.target.value)} />
          </label>
          <div className="pr-branch-options">
            {matches.map((option) => {
              const selected = value?.key === option.key
              return <button type="button" key={option.key} data-branch-row="" aria-current={selected || undefined}
                title={option.name} onClick={() => choose(option.key)}>
                {selected ? <Check size={15} aria-hidden /> : <GitBranch size={15} aria-hidden />}
                <span className="truncate">{option.name}</span>{option.hint && <small>{option.hint}</small>}
              </button>
            })}
            {!matches.length && <p>일치하는 브랜치가 없습니다.</p>}
          </div>
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  )
}
