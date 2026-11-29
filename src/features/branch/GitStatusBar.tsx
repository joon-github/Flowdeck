import { ArrowDown, ArrowUp, GitPullRequest, RefreshCw } from 'lucide-react'
import { useState } from 'react'
import type { GitViewProps } from '../../services/tauri/types'
import { BranchPicker } from './BranchPicker'
import { RemoteMenu } from './RemoteMenu'
import './branch.css'

export function GitStatusBar(props: GitViewProps) {
  return <RepositoryStatus key={props.repository.id} {...props} />
}

function RepositoryStatus(props: GitViewProps) {
  const { status, busy } = props
  const [remoteRequest, setRemoteRequest] = useState<number>(0)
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
      <span className="gw-status__spacer" />
      {status?.upstream && <span className="gw-status__upstream" title={status.upstream}>{status.upstream}</span>}
      <button
        type="button"
        className="gw-status__button"
        disabled={busy || !status?.upstream || status.isDetachedHead}
        title="Pull (fast-forward only)"
        onClick={() => void props.onOperation({ type: 'pull', strategy: 'ffOnly' })}
      >
        <ArrowDown size={13} /> Pull {status?.behind ? <span>{status.behind}</span> : null}
      </button>
      <button
        type="button"
        className="gw-status__button"
        disabled={busy || !status?.branch || status.isDetachedHead || status.isUnborn}
        title={status?.upstream ? 'Push commits' : 'Publish branch'}
        onClick={() => status?.upstream ? void props.onOperation({ type: 'push' }) : setRemoteRequest((request) => request + 1)}
      >
        <ArrowUp size={13} /> {status?.upstream ? 'Push' : 'Publish'} {status?.ahead ? <span>{status.ahead}</span> : null}
      </button>
      <RemoteMenu {...props} publishRequest={remoteRequest} />
    </>
  )
}
