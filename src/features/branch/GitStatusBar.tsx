import { GitPullRequest, RefreshCw } from 'lucide-react'
import type { GitViewProps } from '../../services/tauri/types'
import { BranchPicker } from './BranchPicker'
import './branch.css'

export function GitStatusBar(props: GitViewProps) {
  return <RepositoryStatus key={props.repository.id} {...props} />
}

function RepositoryStatus(props: GitViewProps) {
  const { status, busy } = props
  const changed = status ? new Set(
    [status.staged, status.unstaged, status.untracked, status.conflicts].flatMap((files) => files.map(({ path }) => path)),
  ).size : 0

  return (
    <>
      <BranchPicker {...props} />
      <span className="gw-status__changes" title={status?.conflicts.length ? `${status.conflicts.length} conflicting files` : 'Changed files'}>
        <GitPullRequest size={13} />
        {status ? `${changed} ${changed === 1 ? 'change' : 'changes'}` : 'Reading Git status'}
      </span>
      {status?.conflicts.length ? <span className="gw-status__conflicts">{status.conflicts.length} conflicts</span> : null}
      {busy && <span className="gw-status__busy" role="status"><RefreshCw size={12} className="gw-git-spinning" /> Working…</span>}
    </>
  )
}
