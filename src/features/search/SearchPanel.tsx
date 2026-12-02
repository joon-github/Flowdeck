import { ask } from '@tauri-apps/plugin-dialog'
import { CaseSensitive, ChevronDown, ChevronRight, Ellipsis, File, Regex, ReplaceAll, Search, WholeWord, X } from 'lucide-react'
import { useEffect, useMemo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { searchApi } from '../../services/tauri/search'
import type { TextMatch, TextQuery, TextSearch } from '../../services/tauri/search'
import type { FilePosition } from '../editor/lsp-support'
import { Highlight } from './Highlight'
import { replaceInFiles, searchPattern } from './replace'
import './search.css'

const delay = 250
const memory = new Map<string, TextQuery>()
const replaceMemory = new Map<string, { open: boolean; text: string }>()
const emptyQuery: TextQuery = { query: '', caseSensitive: false, wholeWord: false, regex: false, include: '', exclude: '' }

type State =
  | { kind: 'idle' }
  | { kind: 'searching'; previous?: TextSearch }
  | { kind: 'done'; result: TextSearch }
  | { kind: 'error'; message: string }

function matchRange(pattern: RegExp | null, text: string, from: number) {
  if (!pattern) return null
  for (const start of [Math.max(0, from), 0]) {
    pattern.lastIndex = start
    const found = pattern.exec(text)
    if (found && found[0].length > 0) return { start: found.index, end: found.index + found[0].length }
  }
  return null
}

function group(matches: TextMatch[]) {
  const files = new Map<string, TextMatch[]>()
  for (const match of matches) files.set(match.path, [...(files.get(match.path) ?? []), match])
  return [...files]
}

interface Props {
  repositoryId: string
  revision?: number
  focusRequest: number
  onOpen: (path: string, position: FilePosition) => void
}

export function SearchPanel({ repositoryId, revision, focusRequest, onOpen }: Props) {
  const [query, setQueryState] = useState(() => memory.get(repositoryId) ?? emptyQuery)
  const [filters, setFilters] = useState(() => Boolean(query.include || query.exclude))
  const [state, setState] = useState<State>({ kind: 'idle' })
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set())
  const [selected, setSelected] = useState('')
  const [replace, setReplaceState] = useState(() => replaceMemory.get(repositoryId) ?? { open: false, text: '' })
  const [applying, setApplying] = useState(false)
  const [outcome, setOutcome] = useState<{ text: string; error?: boolean } | null>(null)
  const input = useRef<HTMLInputElement>(null)
  const sequence = useRef(0)
  const immediate = useRef(false)

  const setQuery = (next: TextQuery) => {
    memory.set(repositoryId, next)
    setQueryState(next)
  }
  const setReplace = (next: { open: boolean; text: string }) => {
    replaceMemory.set(repositoryId, next)
    setReplaceState(next)
  }

  useEffect(() => {
    input.current?.focus()
    input.current?.select()
  }, [focusRequest])

  useEffect(() => {
    const id = ++sequence.current
    const wait = immediate.current ? 0 : delay
    immediate.current = false
    if (!query.query) {
      setState({ kind: 'idle' })
      return
    }
    setState((current) => ({ kind: 'searching', previous: current.kind === 'done' ? current.result : current.kind === 'searching' ? current.previous : undefined }))
    const timer = setTimeout(() => {
      searchApi.text(repositoryId, query)
        .then((result) => { if (sequence.current === id) setState({ kind: 'done', result }) })
        .catch((reason: unknown) => { if (sequence.current === id) setState({ kind: 'error', message: String(reason) }) })
    }, wait)
    return () => clearTimeout(timer)
  }, [query, repositoryId, revision])

  const result = state.kind === 'done' ? state.result : state.kind === 'searching' ? state.previous : undefined
  const files = useMemo(() => group(result?.matches ?? []), [result])
  const pattern = useMemo(() => searchPattern(query), [query])
  const single = useMemo(() => pattern && new RegExp(pattern.source, pattern.flags.replace('g', '')), [pattern])
  const canReplace = Boolean(state.kind === 'done' && files.length && pattern && !result?.truncated && !applying)

  const applyReplace = async (paths: string[]) => {
    const count = files.filter(([path]) => paths.includes(path)).reduce((sum, [, matches]) => sum + matches.length, 0)
    const target = paths.length === 1 ? paths[0] : `${paths.length}개 파일`
    if (!await ask(`${target}에서 "${query.query}" ${count.toLocaleString()}곳을 "${replace.text}"(으)로 바꿀까요?\n저장 후에는 Git 변경 사항에서 되돌릴 수 있습니다.`,
      { title: '바꾸기', kind: 'warning', okLabel: '바꾸기', cancelLabel: '취소' })) return
    setApplying(true)
    setOutcome(null)
    try {
      const done = await replaceInFiles(repositoryId, paths, query, replace.text)
      const failed = done.failures.map(({ path, message }) => `${path}: ${message}`).join('\n')
      setOutcome({
        text: `${done.files}개 파일에서 ${done.replacements.toLocaleString()}곳을 바꿨습니다.${failed ? `\n건너뜀\n${failed}` : ''}`,
        error: done.failures.length > 0,
      })
    } finally {
      setApplying(false)
      immediate.current = true
      setQuery({ ...query })
    }
  }

  const toggle = (key: 'caseSensitive' | 'wholeWord' | 'regex') => {
    immediate.current = true
    setQuery({ ...query, [key]: !query[key] })
  }

  const option = (key: 'caseSensitive' | 'wholeWord' | 'regex', label: string, icon: ReactNode) => (
    <button type="button" className="search-option" aria-label={label} title={label} aria-pressed={query[key]} onClick={() => toggle(key)}>
      {icon}
    </button>
  )

  const summary = state.kind === 'error' ? null
    : !query.query ? null
    : !result ? '검색 중…'
    : result.matches.length === 0 ? (state.kind === 'searching' ? '검색 중…' : '결과가 없습니다.')
    : `${files.length}개 파일에서 ${result.matches.length.toLocaleString()}${result.truncated ? '+' : ''}개 결과`

  return (
    <section className="search-panel" aria-label="검색">
      <header className="file-panel-header" data-workspace-dock-header="sidebar">
        <Search size={15} aria-hidden="true" />
        <h2>검색</h2>
      </header>
      <div className="search-row">
      <button type="button" className="search-option search-replace-toggle" aria-label="바꾸기" title="바꾸기" aria-expanded={replace.open}
        onClick={() => setReplace({ ...replace, open: !replace.open })}>
        {replace.open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
      </button>
      <div className="search-fields">
      <div className="search-field" data-invalid={(query.regex && query.query && !pattern) || undefined}>
        <Search size={14} aria-hidden="true" />
        <input ref={input} aria-label="파일 내용 검색" placeholder="검색 (⇧⌘F)" value={query.query} spellCheck={false} autoComplete="off"
          onChange={(event) => setQuery({ ...query, query: event.target.value })}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !event.nativeEvent.isComposing) {
              immediate.current = true
              setQuery({ ...query })
            } else if (event.key === 'Escape' && query.query) {
              event.stopPropagation()
              setQuery({ ...query, query: '' })
            }
          }} />
        {query.query && (
          <button type="button" className="search-option" aria-label="검색어 지우기" title="검색어 지우기"
            onClick={() => { setQuery({ ...query, query: '' }); input.current?.focus() }}><X size={13} /></button>
        )}
        {option('caseSensitive', '대/소문자 구분', <CaseSensitive size={15} />)}
        {option('wholeWord', '단어 단위로', <WholeWord size={15} />)}
        {option('regex', '정규식 사용', <Regex size={14} />)}
      </div>
      {replace.open && (
        <div className="search-field">
          <ReplaceAll size={14} aria-hidden="true" />
          <input aria-label="바꿀 내용" placeholder={query.regex ? '바꾸기 ($1로 그룹 사용)' : '바꾸기'} value={replace.text} spellCheck={false} autoComplete="off"
            onChange={(event) => setReplace({ ...replace, text: event.target.value })} />
          <button type="button" className="search-option" aria-label="모두 바꾸기" title={result?.truncated ? '결과가 너무 많아 모두 바꿀 수 없습니다' : '모두 바꾸기'}
            disabled={!canReplace} onClick={() => void applyReplace(files.map(([path]) => path))}>
            <ReplaceAll size={14} />
          </button>
        </div>
      )}
      </div>
      </div>
      <div className="search-filters-toggle">
        <button type="button" className="search-option" aria-label="포함/제외 경로" title="포함/제외 경로" aria-expanded={filters}
          aria-pressed={Boolean(query.include || query.exclude)} onClick={() => setFilters((open) => !open)}>
          <Ellipsis size={14} />
        </button>
      </div>
      {filters && (
        <div className="search-filters">
          <label>
            <span>포함할 파일</span>
            <input value={query.include} placeholder="예: src, *.ts, src/**/*.tsx" spellCheck={false} autoComplete="off"
              onChange={(event) => setQuery({ ...query, include: event.target.value })} />
          </label>
          <label>
            <span>제외할 파일</span>
            <input value={query.exclude} placeholder="예: *.test.ts, generated" spellCheck={false} autoComplete="off"
              onChange={(event) => setQuery({ ...query, exclude: event.target.value })} />
          </label>
        </div>
      )}
      <p className="search-summary" role="status" data-busy={state.kind === 'searching' || undefined}>
        {state.kind === 'error' ? <span className="search-error">{state.message}</span> : summary}
      </p>
      {outcome && <p className="search-outcome" role="status" data-error={outcome.error || undefined}>{outcome.text}</p>}
      {result?.truncated && <p className="search-note">결과가 너무 많아 처음 {result.matches.length.toLocaleString()}개만 표시합니다. 검색어를 더 구체적으로 입력하세요.</p>}
      <ul className="search-results" aria-label="검색 결과" aria-busy={state.kind === 'searching'}>
        {files.map(([path, matches]) => {
          const closed = collapsed.has(path)
          const slash = path.lastIndexOf('/') + 1
          return (
            <li key={path} className="search-file">
              <div className="search-file-row">
              <button type="button" className="search-file-header" aria-expanded={!closed} title={path}
                onClick={() => setCollapsed((current) => {
                  const next = new Set(current)
                  if (closed) next.delete(path)
                  else next.add(path)
                  return next
                })}>
                {closed ? <ChevronRight size={13} aria-hidden="true" /> : <ChevronDown size={13} aria-hidden="true" />}
                <File size={13} aria-hidden="true" />
                <span className="search-file-name">{path.slice(slash)}</span>
                {slash > 0 && <span className="search-file-dir">{path.slice(0, slash - 1)}</span>}
                <span className="search-count">{matches.length}</span>
              </button>
              {replace.open && (
                <button type="button" className="search-option search-file-replace" aria-label={`${path}에서 모두 바꾸기`} title="이 파일에서 모두 바꾸기"
                  disabled={!canReplace} onClick={() => void applyReplace([path])}>
                  <ReplaceAll size={13} />
                </button>
              )}
              </div>
              {!closed && (
                <ul>
                  {matches.map((match) => {
                    const key = `${path}:${match.line}:${match.character}`
                    const indent = match.preview.length - match.preview.trimStart().length
                    const text = match.preview.slice(indent).trimEnd()
                    const range = matchRange(pattern, match.preview, match.character - match.previewStart)
                    const positions = range ? Array.from({ length: range.end - range.start }, (_, index) => range.start + index) : []
                    return (
                      <li key={key}>
                        <button type="button" className="search-match" aria-current={selected === key || undefined}
                          title={`${path}:${match.line + 1}`}
                          onClick={() => {
                            setSelected(key)
                            onOpen(path, { line: match.line, character: match.character })
                          }}>
                          <span className="search-line">{match.line + 1}</span>
                          <code>
                            {match.previewStart > 0 && '…'}
                            {replace.open && range && single ? (() => {
                              const start = Math.max(0, range.start - indent)
                              const end = Math.max(start, range.end - indent)
                              const found = text.slice(start, end)
                              return <>{text.slice(0, start)}<del>{found}</del><ins>{query.regex ? found.replace(single, replace.text) : replace.text}</ins>{text.slice(end)}</>
                            })() : <Highlight text={text} positions={positions} offset={indent} />}
                          </code>
                        </button>
                      </li>
                    )
                  })}
                </ul>
              )}
            </li>
          )
        })}
      </ul>
    </section>
  )
}
