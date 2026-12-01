import { useCallback, useState } from 'react'
import { GitPullRequest, Plus, RefreshCw, X } from 'lucide-react'
import { IconButton } from '../../components/ui/IconButton'
import { pullRequestsApi } from '../../services/tauri/pull-requests'
import type { PullFilter, PullRemote } from '../../services/tauri/pull-requests'
import type { Repository } from '../../services/tauri/types'
import { PullComposer } from './PullComposer'
import { PullView } from './PullView'
import { pullState, useRead } from './requests'
import './pull-requests.css'

export function PullRequests({ repository, onClose }: { repository: Repository; onClose: () => void }) {
  const remotes = useRead(useCallback(() => pullRequestsApi.remotes(repository.id), [repository.id]))
  const [remoteName, setRemoteName] = useState('')
  const remote = remotes.data?.find(({ name }) => name === remoteName) ?? remotes.data?.[0]

  return (
    <section className="pr-screen" aria-label="Pull Requests">
      <header className="pr-toolbar">
        <div className="pr-toolbar-title"><GitPullRequest size={18} aria-hidden /><h1>Pull Requests</h1></div>
        {remotes.data && remotes.data.length > 1 && <select aria-label="GitHub 원격" value={remote?.name}
          onChange={(event) => setRemoteName(event.target.value)}>
          {remotes.data.map(({ name, slug }) => <option key={name} value={name}>{name} · {slug}</option>)}
        </select>}
        {remote && remotes.data?.length === 1 && <span className="pr-repo truncate" title={remote.slug}>{remote.slug}</span>}
        <IconButton className="pr-close" label="PR 화면 닫기" onClick={onClose}><X size={17} /></IconButton>
      </header>
      {remote ? <PullWorkspace key={remote.name} repository={repository} remote={remote} />
        : <div className="pr-placeholder">
          {remotes.error ? <p role="alert">{remotes.error}</p>
            : remotes.data ? <p>이 프로젝트에 github.com 원격 저장소를 추가하면 PR을 사용할 수 있습니다.</p>
              : <p role="status">원격 저장소를 확인하는 중…</p>}
          {(remotes.data || remotes.error) && <button type="button" className="pr-button" onClick={remotes.reload}>다시 확인</button>}
        </div>}
    </section>
  )
}

function PullWorkspace({ repository, remote }: { repository: Repository; remote: PullRemote }) {
  const [filter, setFilter] = useState<PullFilter>('open')
  const [search, setSearch] = useState('')
  const [active, setActive] = useState<number | 'new' | null>(null)
  const list = useRead(useCallback(() => pullRequestsApi.list(repository.id, remote.name, filter), [repository.id, remote.name, filter]))
  const query = search.trim().toLowerCase()
  const items = list.data?.items.filter((item) => !query
    || [item.title, item.headRefName, item.author?.login ?? '', String(item.number), `#${item.number}`]
      .some((text) => text.toLowerCase().includes(query)))

  return (
    <div className="pr-layout" data-detail={active !== null || undefined}>
      <aside className="pr-list" aria-label="PR 목록">
        <div className="pr-list-controls">
          <button type="button" className="primary-button" disabled={!list.data?.defaultBranch}
            onClick={() => setActive('new')}><Plus size={15} /> 새 PR</button>
          <IconButton label="PR 목록 새로고침" onClick={list.reload}><RefreshCw size={16} /></IconButton>
          <div className="pr-filters">
            <select aria-label="PR 상태" value={filter} onChange={(event) => setFilter(event.target.value as PullFilter)}>
              <option value="open">열림</option><option value="merged">머지됨</option>
              <option value="closed">닫힘</option><option value="all">전체</option>
            </select>
            <input type="search" placeholder="목록 검색" aria-label="PR 검색" value={search} onChange={(event) => setSearch(event.target.value)} />
          </div>
        </div>
        <div className="pr-list-scroll">
          {list.error && <p className="pr-error" role="alert">{list.error}</p>}
          {list.data?.items.length === 50 && <p className="pr-list-note">최근 PR 50개</p>}
          {items?.map((item) => (
            <button type="button" className="pr-row" key={item.number} aria-current={active === item.number || undefined}
              onClick={() => setActive(item.number)}>
              <GitPullRequest className="pr-row-icon" size={16} data-state={item.state} aria-hidden />
              <span className="pr-row-text"><strong>{item.title}</strong>
                <small>#{item.number} · {pullState(item)}{item.author?.login ? ` · ${item.author.login}` : ''}</small>
              </span>
            </button>
          ))}
          {items?.length === 0 && <p className="pr-list-note">{query ? '검색 결과가 없습니다.' : '이 상태의 PR이 없습니다.'}</p>}
          {!list.data && !list.error && <p role="status" className="pr-list-note">PR 목록을 불러오는 중…</p>}
        </div>
      </aside>
      <div className="pr-main">
        {active === 'new' && <PullComposer repository={repository} remote={remote} defaultBranch={list.data?.defaultBranch ?? ''}
          onBack={() => setActive(null)} onCreated={(number) => { setActive(number); list.reload() }} />}
        {typeof active === 'number' && <PullView key={active} repository={repository} remote={remote} number={active}
          onBack={() => setActive(null)} onChanged={list.reload} />}
        {active === null && <div className="pr-placeholder">
          <GitPullRequest size={30} strokeWidth={1.4} aria-hidden />
          <p>{items?.length ? '목록에서 PR을 선택하세요.' : '현재 브랜치의 변경사항으로 PR을 만들 수 있습니다.'}</p>
        </div>}
      </div>
    </div>
  )
}
