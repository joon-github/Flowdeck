import * as Dropdown from '@radix-ui/react-dropdown-menu'
import { ask } from '@tauri-apps/plugin-dialog'
import { ArrowDown, ChevronDown, GitMerge, GitPullRequest, RefreshCw, ShieldAlert } from 'lucide-react'
import { protectedBranches, upstreamBranch } from '../history/commit-refs'
import { useEffect, useRef, useState } from 'react'
import { api } from '../../services/tauri/client'
import type { GitViewProps } from '../../services/tauri/types'
import { GitActionDialog } from './GitActionDialog'

type RemoteAction = 'publish' | 'upstream'

const activeBranchName = (status: GitViewProps['status']) => status?.branch && !status.isDetachedHead ? status.branch : null

export function RemoteMenu({ repository, status, busy, onOperation, onError, publishRequest }: GitViewProps & { publishRequest: number }) {
  const [menuOpen, setMenuOpen] = useState(false)
  const [remoteNames, setRemoteNames] = useState<string[]>([])
  const [remoteBranches, setRemoteBranches] = useState<string[]>([])
  const [remote, setRemote] = useState('')
  const [branch, setBranch] = useState('')
  const [loading, setLoading] = useState(false)
  const [action, setAction] = useState<RemoteAction | null>(null)
  const lastPublishRequest = useRef(0)
  const errorHandler = useRef(onError)
  const upstream = status?.upstream
  const currentBranch = status?.branch

  useEffect(() => { errorHandler.current = onError }, [onError])

  useEffect(() => {
    if (!publishRequest || publishRequest === lastPublishRequest.current) return
    lastPublishRequest.current = publishRequest
    setBranch(currentBranch ?? '')
    setRemote('')
    setAction('publish')
  }, [currentBranch, publishRequest])

  useEffect(() => {
    if (!menuOpen && !action) return
    let active = true
    setLoading(true)
    const branches = action === 'upstream'
      ? api.branches(repository.id).then((entries) => entries.filter((entry) => entry.remote).map((entry) => entry.name))
      : Promise.resolve([])
    void Promise.all([api.remotes(repository.id), branches]).then(([names, refs]) => {
      if (!active) return
      setRemoteNames(names)
      setRemoteBranches(refs)
      const currentRemote = names.find((name) => upstream?.startsWith(`${name}/`))
      setRemote((selected) => names.includes(selected) ? selected : currentRemote ?? names[0] ?? '')
      if (action === 'upstream') setBranch(upstream ?? refs[0] ?? '')
    }).catch((error) => {
      if (active) errorHandler.current(String(error))
    }).finally(() => {
      if (active) setLoading(false)
    })
    return () => { active = false }
  }, [action, menuOpen, repository.id, upstream])

  async function submit() {
    const operation = action === 'publish'
      ? { type: 'publish' as const, remote, branch: branch.trim() }
      : { type: 'setUpstream' as const, upstream: branch }
    if (await onOperation(operation)) setAction(null)
  }

  const isPublish = action === 'publish'
  const upstreamName = upstreamBranch(upstream, remoteNames)
  const forceBlocked = !upstream || !activeBranchName(status) || (upstreamName !== null && protectedBranches.includes(upstreamName))

  async function forcePush() {
    if (await ask(`${upstream}을(를) 로컬 ${currentBranch} 브랜치 상태로 덮어씁니다. 마지막 Fetch 이후 다른 사람이 푸시했다면 안전하게 실패합니다.`, {
      title: '강제 푸시', kind: 'warning', okLabel: '강제 푸시', cancelLabel: '취소',
    })) await onOperation({ type: 'forcePush' })
  }
  const activeBranch = currentBranch && !status?.isDetachedHead && !status?.isUnborn

  return (
    <>
      <Dropdown.Root open={menuOpen} onOpenChange={setMenuOpen}>
        <Dropdown.Trigger asChild>
          <button type="button" className="gw-status__button gw-status__menu" aria-label="Remote actions" title="Remote actions" disabled={busy}>
            <ChevronDown size={14} />
          </button>
        </Dropdown.Trigger>
        <Dropdown.Portal>
          <Dropdown.Content className="gw-git-menu" side="bottom" align="end" sideOffset={6}>
            <Dropdown.Item className="gw-git-item" onSelect={() => void onOperation({ type: 'fetch' })}><RefreshCw size={14} /> Fetch all remotes</Dropdown.Item>
            {remoteNames.map((name) => (
              <Dropdown.Item className="gw-git-item" key={name} onSelect={() => void onOperation({ type: 'fetch', remote: name })}><ArrowDown size={14} /> Fetch from {name}</Dropdown.Item>
            ))}
            <Dropdown.Separator className="gw-git-menu-line" />
            <Dropdown.Item className="gw-git-item" disabled={!upstream} onSelect={() => void onOperation({ type: 'pull', strategy: 'merge' })}><GitMerge size={14} /> Pull with merge</Dropdown.Item>
            <Dropdown.Item className="gw-git-item" disabled={!upstream} onSelect={() => void onOperation({ type: 'pull', strategy: 'rebase' })}><GitPullRequest size={14} /> Pull with rebase</Dropdown.Item>
            <Dropdown.Item className="gw-git-item" disabled={!upstream} onSelect={() => void onOperation({ type: 'sync' })}><RefreshCw size={14} /> Sync Changes</Dropdown.Item>
            <Dropdown.Item className="gw-git-item gw-git-item--danger" disabled={forceBlocked} onSelect={() => void forcePush()}
              title={forceBlocked && upstream ? '기본 브랜치(main, master)는 강제 푸시할 수 없습니다.' : '원격이 그사이 바뀌지 않았을 때만 덮어씁니다 (--force-with-lease).'}>
              <ShieldAlert size={14} /> 강제 푸시 (안전 모드)
            </Dropdown.Item>
            <Dropdown.Separator className="gw-git-menu-line" />
            <Dropdown.Item className="gw-git-item" disabled={!activeBranch} onSelect={() => setAction('upstream')}><GitPullRequest size={14} /> Set upstream branch</Dropdown.Item>
          </Dropdown.Content>
        </Dropdown.Portal>
      </Dropdown.Root>
      <GitActionDialog
        open={Boolean(action)}
        onClose={() => setAction(null)}
        title={isPublish ? 'Publish branch' : 'Set upstream branch'}
        description={isPublish ? `Push “${currentBranch ?? ''}” and track the destination branch.` : 'Choose the remote branch to track.'}
        action={isPublish ? 'Publish branch' : 'Set upstream'}
        disabled={busy || loading || !branch.trim() || (isPublish ? !remote : !remoteBranches.includes(branch))}
        onSubmit={() => void submit()}
      >
        {isPublish ? (
          <>
            <label>
              Remote
              <select value={remote} onChange={(event) => setRemote(event.currentTarget.value)} disabled={loading || !remoteNames.length}>
                {!remoteNames.length && <option value="">{loading ? 'Reading remotes…' : 'No remotes configured'}</option>}
                {remoteNames.map((name) => <option key={name} value={name}>{name}</option>)}
              </select>
            </label>
            <label>
              Branch
              <input value={branch} onChange={(event) => setBranch(event.currentTarget.value)} spellCheck={false} autoComplete="off" />
            </label>
          </>
        ) : (
          <label>
            Remote branch
            <select value={branch} onChange={(event) => setBranch(event.currentTarget.value)} disabled={loading || !remoteBranches.length}>
              {!remoteBranches.length && <option value="">{loading ? 'Reading branches…' : 'No remote branches found'}</option>}
              {remoteBranches.map((name) => <option key={name} value={name}>{name}</option>)}
            </select>
          </label>
        )}
      </GitActionDialog>
    </>
  )
}
