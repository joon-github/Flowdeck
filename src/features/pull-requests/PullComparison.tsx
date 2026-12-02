import { ChevronRight, FileDiff, GitCommitHorizontal } from 'lucide-react'
import { useCallback, useState } from 'react'
import { pullRequestsApi } from '../../services/tauri/pull-requests'
import type { PullComparison as Comparison, PullSource } from '../../services/tauri/pull-requests'
import type { HistoryFile } from '../../services/tauri/types'
import { PullPatchPreview } from './PullPatchPreview'
import { useRead } from './requests'

const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' })
const changeLabels: Record<string, string> = { A: '추가', D: '삭제', M: '수정', R: '이름 변경', C: '복사', T: '유형 변경' }

export function ComparisonCommits({ data }: { data: Comparison }) {
  if (!data.commits.length) return <p className="pr-muted">비교 브랜치에 추가된 커밋이 없습니다.</p>

  return <div className="pr-comparison">
    {data.commitCount > data.commits.length && <p className="pr-muted">
      커밋 {data.commitCount.toLocaleString()}개 중 {data.commits.length}개를 표시합니다.
    </p>}
    <ol className="pr-compare-list" aria-label="PR에 포함될 커밋">
      {data.commits.map((commit) => <li className="pr-commit-row" key={commit.hash}>
        <GitCommitHorizontal size={16} aria-hidden />
        <div><strong>{commit.message || '(메시지 없음)'}</strong>
          <small>{commit.author}{commit.author && commit.date && ' · '}
            {Number.isNaN(Date.parse(commit.date)) ? commit.date : dateFormat.format(new Date(commit.date))}
          </small>
        </div>
        <code title={commit.hash}>{commit.hash.slice(0, 7)}</code>
      </li>)}
    </ol>
  </div>
}

export function ComparisonFiles({ data, source, repositoryId, remote }: {
  data: Comparison
  source: PullSource
  repositoryId: string
  remote: string
}) {
  const [selected, setSelected] = useState<string | null>(null)
  if (!data.files.length) return <p className="pr-muted">선택한 브랜치에서 달라진 파일이 없습니다.</p>

  return <div className="pr-comparison">
    {data.filesTruncated && <p className="pr-muted">변경 파일을 처음 {data.files.length}개까지 표시합니다.</p>}
    <ul className="pr-compare-list" aria-label="PR에 포함될 변경 파일">
      {data.files.map((file) => <li key={file.path}>
        <button type="button" className="pr-compare-file" aria-expanded={selected === file.path}
          onClick={() => setSelected(selected === file.path ? null : file.path)}>
          <ChevronRight size={15} aria-hidden />
          <FileDiff size={15} aria-hidden />
          <span><strong>{file.path}</strong>{file.originalPath && <small>이전 경로 {file.originalPath}</small>}</span>
          <small data-change={file.status}>{changeLabels[file.status] ?? '변경'}</small>
        </button>
        {selected === file.path && <ComparisonFilePatch repositoryId={repositoryId} remote={remote} source={source} file={file} />}
      </li>)}
    </ul>
  </div>
}

function ComparisonFilePatch({ repositoryId, remote, source, file }: {
  repositoryId: string
  remote: string
  source: PullSource
  file: HistoryFile
}) {
  const diff = useRead(useCallback(() => pullRequestsApi.compareFile(repositoryId, remote, source, file),
    [repositoryId, remote, source, file]))
  return <div className="pr-compare-patch">
    {diff.error ? <>
      <p className="pr-error" role="alert">{diff.error}</p>
      <button type="button" className="pr-button" onClick={diff.reload}>Diff 다시 불러오기</button>
    </> : !diff.data ? <p className="pr-muted" role="status">파일 Diff를 불러오는 중…</p>
      : <>
        {diff.data.truncated && <p className="pr-muted">파일 Diff가 커서 일부만 표시합니다.</p>}
        {diff.data.text ? <PullPatchPreview name={file.path} text={diff.data.text} />
          : <p className="pr-muted">이 파일의 텍스트 Diff를 표시할 수 없습니다.</p>}
      </>}
  </div>
}
