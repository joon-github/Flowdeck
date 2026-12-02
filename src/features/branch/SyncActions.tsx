import { ArrowDown, ArrowUp, Cloud } from 'lucide-react'
import { useState } from 'react'
import type { GitViewProps } from '../../services/tauri/types'
import { RemoteMenu } from './RemoteMenu'
import './branch.css'

export function SyncActions(props: GitViewProps) {
  const { status, busy } = props
  const [publishRequest, setPublishRequest] = useState(0)

  return (
    <div className="gw-sync" role="group" aria-label="원격 동기화">
      <span className="gw-sync__upstream" title={status?.upstream ?? '추적 중인 원격 브랜치 없음'}>
        <Cloud size={13} aria-hidden="true" />
        <span>{status?.upstream ?? '원격 브랜치 없음'}</span>
      </span>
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
        onClick={() => status?.upstream ? void props.onOperation({ type: 'push' }) : setPublishRequest((request) => request + 1)}
      >
        <ArrowUp size={13} /> {status?.upstream ? 'Push' : 'Publish'} {status?.ahead ? <span>{status.ahead}</span> : null}
      </button>
      <RemoteMenu {...props} publishRequest={publishRequest} />
    </div>
  )
}
