import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { writeText } from '@tauri-apps/plugin-clipboard-manager'
import { ask } from '@tauri-apps/plugin-dialog'
import {
  Cherry, Copy, Ellipsis, GitBranchPlus, GitMerge, GitPullRequestArrow, LocateFixed, RotateCcw, Tag, Trash2, Undo2, Upload,
} from 'lucide-react'
import { useState } from 'react'
import type { ReactNode } from 'react'
import { GitActionDialog } from '../branch/GitActionDialog'
import type { Commit, GitOperation, GitStatus, OperationResult, ResetMode } from '../../services/tauri/types'
import { protectedBranches, upstreamBranch } from './commit-refs'
import type { CommitRefs } from './commit-refs'
import '../source-control/source-control.css'
import '../branch/branch.css'

export interface CommitGit {
  status: GitStatus | null
  busy: boolean
  remotes: string[]
  onOperation: (operation: GitOperation) => Promise<OperationResult | undefined>
  onError: (message: string) => void
}

export type CommitDialog = { kind: 'revert' | 'branch' | 'tag'; commit: Commit }

const short = (hash: string) => hash.slice(0, 8)

function Item({ icon, children, danger, disabled, onSelect }: {
  icon: ReactNode; children: ReactNode; danger?: boolean; disabled?: boolean; onSelect: () => void
}) {
  return (
    <Dropdown.Item className={danger ? 'gw-git-item gw-git-item--danger' : 'gw-git-item'} disabled={disabled} onSelect={onSelect}>
      {icon}{children}
    </Dropdown.Item>
  )
}

export function CommitMenu({ commit, refs, git, open, onOpenChange, onDialog }: {
  commit: Commit; refs: CommitRefs; git: CommitGit; open: boolean
  onOpenChange: (open: boolean) => void; onDialog: (dialog: CommitDialog) => void
}) {
  const { status, busy, remotes, onOperation, onError } = git
  const blocked = busy || Boolean(status?.inProgress)
  const isHead = status?.head === commit.hash
  const branch = status?.branch
  const merging = refs.branches.find((name) => name !== branch) ?? refs.remoteBranches[0]
  const reference = merging ?? commit.hash
  const label = merging ?? short(commit.hash)
  const remote = remotes.find((name) => status?.upstream?.startsWith(`${name}/`)) ?? remotes[0]

  const confirmThen = async (message: string, title: string, operation: GitOperation, kind: 'info' | 'warning' = 'info') => {
    if (await ask(message, { title, kind, okLabel: title, cancelLabel: '취소' })) await onOperation(operation)
  }
  const copy = (text: string) => void writeText(text).catch(() => onError('클립보드에 복사할 수 없습니다.'))

  return (
    <Dropdown.Root open={open} onOpenChange={onOpenChange} modal={false}>
      <Dropdown.Trigger asChild>
        <button type="button" className="history-commit-more" aria-label={`${short(commit.hash)} 커밋 작업`} title="커밋 작업 (우클릭)">
          <Ellipsis size={15} aria-hidden="true" />
        </button>
      </Dropdown.Trigger>
      <Dropdown.Portal>
        <Dropdown.Content className="gw-git-menu history-commit-menu" align="end" sideOffset={4} collisionPadding={8}>
          <Dropdown.Label className="history-commit-menu__label"><code>{short(commit.hash)}</code> {commit.message || '제목 없는 커밋'}</Dropdown.Label>
          <Item icon={<LocateFixed size={14} />} disabled={blocked || isHead}
            onSelect={() => void onOperation({ type: 'checkoutCommit', hash: commit.hash })}>이 커밋 체크아웃</Item>
          <Item icon={<GitBranchPlus size={14} />} disabled={blocked} onSelect={() => onDialog({ kind: 'branch', commit })}>여기서 브랜치 만들기…</Item>
          <Item icon={<Tag size={14} />} disabled={blocked} onSelect={() => onDialog({ kind: 'tag', commit })}>태그 만들기…</Item>
          <Dropdown.Separator className="gw-git-menu-line" />
          <Item icon={<Cherry size={14} />} disabled={blocked || isHead}
            onSelect={() => void onOperation({ type: 'cherryPick', hash: commit.hash, noCommit: false })}>현재 브랜치에 체리픽</Item>
          <Item icon={<Cherry size={14} />} disabled={blocked || isHead}
            onSelect={() => void onOperation({ type: 'cherryPick', hash: commit.hash, noCommit: true })}>변경사항만 가져오기 (커밋 안 함)</Item>
          <Item icon={<Undo2 size={14} />} disabled={blocked}
            onSelect={() => void confirmThen(`${short(commit.hash)} 커밋의 변경을 취소하는 새 커밋을 만듭니다. 히스토리는 그대로 유지됩니다.`, '커밋 되돌리기', { type: 'revert', hash: commit.hash })}>
            이 커밋 되돌리기 (Revert)
          </Item>
          <Item icon={<RotateCcw size={14} />} disabled={blocked || isHead || status?.isUnborn}
            onSelect={() => onDialog({ kind: 'revert', commit })}>이 커밋 상태로 되돌리기…</Item>
          <Dropdown.Separator className="gw-git-menu-line" />
          <Item icon={<GitMerge size={14} />} disabled={blocked || isHead || !branch}
            onSelect={() => void confirmThen(`${label}을(를) ${branch} 브랜치에 병합합니다.`, '병합', { type: 'merge', reference, noFf: false })}>
            {label}을(를) {branch ?? '현재 브랜치'}에 병합
          </Item>
          <Item icon={<GitPullRequestArrow size={14} />} disabled={blocked || isHead || !branch}
            onSelect={() => void confirmThen(`${branch} 브랜치의 커밋을 ${label} 위로 다시 적용합니다. 이미 푸시한 브랜치라면 이후 강제 푸시가 필요합니다.`, '리베이스', { type: 'rebase', reference }, 'warning')}>
            {branch ?? '현재 브랜치'}을(를) {label} 위로 리베이스
          </Item>
          {refs.tags.map((tag) => (
            <div key={tag}>
              <Dropdown.Separator className="gw-git-menu-line" />
              <Item icon={<Upload size={14} />} disabled={blocked || !remote}
                onSelect={() => remote && void onOperation({ type: 'pushTag', name: tag, remote })}>태그 {tag} 푸시{remote ? ` (${remote})` : ''}</Item>
              <Item icon={<Trash2 size={14} />} danger disabled={blocked}
                onSelect={() => void confirmThen(`로컬 태그 ${tag}을(를) 삭제합니다. 원격 태그는 그대로 남습니다.`, '태그 삭제', { type: 'deleteTag', name: tag }, 'warning')}>
                태그 {tag} 삭제
              </Item>
            </div>
          ))}
          <Dropdown.Separator className="gw-git-menu-line" />
          <Item icon={<Copy size={14} />} onSelect={() => copy(commit.hash)}>커밋 해시 복사</Item>
          <Item icon={<Copy size={14} />} onSelect={() => copy(commit.message)}>커밋 메시지 복사</Item>
        </Dropdown.Content>
      </Dropdown.Portal>
    </Dropdown.Root>
  )
}

type RevertChoice = 'restore' | ResetMode

const choices: { value: RevertChoice; title: string; detail: string; badge?: string }[] = [
  { value: 'restore', title: '새 커밋으로 되돌리기', badge: '권장', detail: '히스토리는 그대로 두고, 파일을 이 커밋 상태로 만드는 커밋을 추가합니다. 공유 브랜치에도 안전하게 푸시할 수 있습니다.' },
  { value: 'soft', title: '브랜치 이동 · 변경사항 스테이징', detail: '이후 커밋을 히스토리에서 빼고, 그 변경은 스테이징된 상태로 남깁니다. 커밋을 합칠 때 유용합니다.' },
  { value: 'mixed', title: '브랜치 이동 · 변경사항 유지', detail: '이후 커밋을 히스토리에서 빼고, 그 변경은 작업 폴더에 남깁니다.' },
  { value: 'hard', title: '브랜치 이동 · 모두 버리기', detail: '이후 커밋과 커밋하지 않은 변경을 모두 버립니다. 되돌리기 어렵습니다.' },
]

export function RevertDialog({ commit, git, onClose }: { commit: Commit; git: CommitGit; onClose: () => void }) {
  const { status, busy, remotes, onOperation } = git
  const dirty = (status?.staged.length ?? 0) + (status?.unstaged.length ?? 0)
  const [choice, setChoice] = useState<RevertChoice>(dirty ? 'mixed' : 'restore')
  const [publish, setPublish] = useState(false)
  const target = upstreamBranch(status?.upstream, remotes)
  const rewrites = choice !== 'restore'
  const guarded = rewrites && target !== null && protectedBranches.includes(target)
  const publishNote = !status?.branch ? '분리된 HEAD에서는 원격에 반영할 수 없습니다.'
    : !status.upstream ? '추적 중인 원격 브랜치가 없습니다.'
    : guarded ? `${status.upstream}은 기본 브랜치라 강제 푸시할 수 없습니다. ‘새 커밋으로 되돌리기’를 사용하세요.`
    : rewrites ? `${status.upstream}을 강제 푸시(--force-with-lease)로 덮어씁니다. 그사이 누가 푸시했다면 실패합니다.`
    : `${status.upstream}에 일반 푸시합니다.`
  const canPublish = Boolean(status?.branch && status.upstream && !guarded)
  const blocked = choice === 'restore' && dirty > 0

  const submit = async () => {
    const push = publish && canPublish
    const operation: GitOperation = choice === 'restore'
      ? { type: 'restoreTo', hash: commit.hash, push }
      : { type: 'reset', hash: commit.hash, mode: choice, forcePush: push }
    if (await onOperation(operation)) onClose()
  }

  return (
    <GitActionDialog open className="history-revert-dialog" onClose={onClose} title="이 커밋 상태로 되돌리기"
      description={`${status?.branch ?? '분리된 HEAD'}을(를) ${short(commit.hash)} “${commit.message || '제목 없는 커밋'}” 상태로 되돌립니다.`}
      action={choice === 'hard' ? '모두 버리고 이동' : choice === 'restore' ? (publish && canPublish ? '되돌리고 푸시' : '되돌리기 커밋 만들기') : (publish && canPublish ? '이동하고 강제 푸시' : '브랜치 이동')}
      danger={choice === 'hard' || (rewrites && publish && canPublish)} disabled={busy || blocked} onSubmit={() => void submit()}>
      <div className="history-choices" role="radiogroup" aria-label="되돌리는 방법">
        {choices.map((option) => (
          <label key={option.value} className="history-choice" data-checked={choice === option.value} data-danger={option.value === 'hard' || undefined}>
            <input type="radio" name="revert-mode" value={option.value} checked={choice === option.value} onChange={() => setChoice(option.value)} />
            <span>
              <strong>{option.title}{option.badge && <em>{option.badge}</em>}</strong>
              <small>{option.detail}</small>
              {option.value === 'restore' && dirty > 0 && <small className="history-choice__warn">커밋하지 않은 변경 {dirty}개를 먼저 커밋하거나 스태시하세요.</small>}
              {option.value === 'hard' && dirty > 0 && <small className="history-choice__warn">커밋하지 않은 변경 {dirty}개도 사라집니다.</small>}
            </span>
          </label>
        ))}
      </div>
      <label className="history-publish" data-disabled={!canPublish || undefined}>
        <input type="checkbox" checked={publish && canPublish} disabled={!canPublish} onChange={(event) => setPublish(event.target.checked)} />
        <span><strong>원격 저장소에도 반영</strong><small>{publishNote}</small></span>
      </label>
    </GitActionDialog>
  )
}

export function BranchDialog({ commit, git, onClose }: { commit: Commit; git: CommitGit; onClose: () => void }) {
  const [name, setName] = useState('')
  const [checkout, setCheckout] = useState(true)
  const submit = async () => {
    if (await git.onOperation({ type: 'createBranchAt', name: name.trim(), hash: commit.hash, checkout })) onClose()
  }
  return (
    <GitActionDialog open onClose={onClose} title="여기서 브랜치 만들기" description={`${short(commit.hash)} 커밋에서 새 브랜치를 만듭니다.`}
      action={checkout ? '만들고 전환' : '만들기'} disabled={git.busy || !name.trim()} onSubmit={() => void submit()}>
      <label>브랜치 이름<input autoFocus value={name} placeholder="feature/hotfix" spellCheck={false} onChange={(event) => setName(event.target.value)} /></label>
      <label className="history-inline-check"><input type="checkbox" checked={checkout} onChange={(event) => setCheckout(event.target.checked)} /> 만든 뒤 바로 전환</label>
    </GitActionDialog>
  )
}

export function TagDialog({ commit, git, onClose }: { commit: Commit; git: CommitGit; onClose: () => void }) {
  const { status, remotes } = git
  const [name, setName] = useState('')
  const [message, setMessage] = useState('')
  const [remote, setRemote] = useState(remotes.find((entry) => status?.upstream?.startsWith(`${entry}/`)) ?? remotes[0] ?? '')
  const [push, setPush] = useState(false)
  const submit = async () => {
    const operation: GitOperation = {
      type: 'createTag', name: name.trim(), hash: commit.hash, message: message.trim() || null, remote: push && remote ? remote : null,
    }
    if (await git.onOperation(operation)) onClose()
  }
  return (
    <GitActionDialog open onClose={onClose} title="태그 만들기" description={`${short(commit.hash)} 커밋에 태그를 붙입니다. 메시지를 적으면 주석 태그가 됩니다.`}
      action={push && remote ? '만들고 푸시' : '만들기'} disabled={git.busy || !name.trim()} onSubmit={() => void submit()}>
      <label>태그 이름<input autoFocus value={name} placeholder="v1.2.0" spellCheck={false} onChange={(event) => setName(event.target.value)} /></label>
      <label>메시지 (선택)<input value={message} placeholder="릴리스 노트 요약" onChange={(event) => setMessage(event.target.value)} /></label>
      {remotes.length > 0 && (
        <div className="history-inline-row">
          <label className="history-inline-check"><input type="checkbox" checked={push} onChange={(event) => setPush(event.target.checked)} /> 원격에 푸시</label>
          <select aria-label="태그를 푸시할 원격" value={remote} disabled={!push} onChange={(event) => setRemote(event.target.value)}>
            {remotes.map((entry) => <option key={entry} value={entry}>{entry}</option>)}
          </select>
        </div>
      )}
    </GitActionDialog>
  )
}
