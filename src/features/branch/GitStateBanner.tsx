import { ask } from '@tauri-apps/plugin-dialog'
import { CircleAlert, GitBranchPlus, Undo2 } from 'lucide-react'
import { useState } from 'react'
import type { GitViewProps, InProgress } from '../../services/tauri/types'
import { GitActionDialog } from './GitActionDialog'

const labels: Record<InProgress, string> = {
  merge: '병합',
  rebase: '리베이스',
  cherryPick: '체리픽',
  revert: '되돌리기',
}

/** Shows a stopped merge/rebase/cherry-pick/revert or a detached HEAD with the actions that end it. */
export function GitStateBanner({ status, busy, onOperation }: GitViewProps) {
  const [naming, setNaming] = useState(false)
  const [name, setName] = useState('')
  if (!status) return null
  const operation = status.inProgress
  if (operation) {
    const conflicts = status.conflicts.length
    const abort = async () => {
      if (await ask(`진행 중인 ${labels[operation]}을(를) 중단하고 시작 전 상태로 되돌립니다.`, {
        title: `${labels[operation]} 중단`, kind: 'warning', okLabel: '중단', cancelLabel: '취소',
      })) await onOperation({ type: 'resolve', resolution: 'abort' })
    }
    return (
      <div className="gw-state" data-tone="warning" role="status">
        <CircleAlert size={14} aria-hidden="true" />
        <span className="gw-state__text">
          <strong>{labels[operation]} 진행 중</strong>
          <small>{conflicts ? `충돌 ${conflicts}개를 해결하고 스테이징한 뒤 계속하세요.` : '충돌을 모두 해결했습니다. 계속 진행할 수 있습니다.'}</small>
        </span>
        <span className="gw-state__actions">
          <button type="button" className="gw-state__primary" disabled={busy || conflicts > 0}
            onClick={() => void onOperation({ type: 'resolve', resolution: 'continue' })}>계속</button>
          {operation !== 'merge' && <button type="button" disabled={busy}
            onClick={() => void onOperation({ type: 'resolve', resolution: 'skip' })}>건너뛰기</button>}
          <button type="button" disabled={busy} onClick={() => void abort()}>중단</button>
        </span>
      </div>
    )
  }
  if (!status.isDetachedHead) return null
  return (
    <div className="gw-state" role="status">
      <CircleAlert size={14} aria-hidden="true" />
      <span className="gw-state__text">
        <strong>분리된 HEAD · {status.head?.slice(0, 8)}</strong>
        <small>여기서 만든 커밋은 브랜치에 남지 않습니다.</small>
      </span>
      <span className="gw-state__actions">
        <button type="button" title="이 위치에서 새 브랜치 만들기" disabled={busy || !status.head} onClick={() => { setName(''); setNaming(true) }}>
          <GitBranchPlus size={13} aria-hidden="true" />브랜치
        </button>
        <button type="button" title="이전 브랜치로 돌아가기" disabled={busy} onClick={() => void onOperation({ type: 'switchPrevious' })}>
          <Undo2 size={13} aria-hidden="true" />돌아가기
        </button>
      </span>
      <GitActionDialog open={naming} onClose={() => setNaming(false)} title="여기서 브랜치 만들기"
        description={`${status.head?.slice(0, 8)} 위치에서 새 브랜치를 만들고 전환합니다.`} action="만들고 전환"
        disabled={busy || !name.trim()} onSubmit={() => {
          if (status.head) void onOperation({ type: 'createBranchAt', name: name.trim(), hash: status.head, checkout: true })
            .then((result) => { if (result) setNaming(false) })
        }}>
        <label>브랜치 이름<input autoFocus value={name} spellCheck={false} onChange={(event) => setName(event.target.value)} /></label>
      </GitActionDialog>
    </div>
  )
}
