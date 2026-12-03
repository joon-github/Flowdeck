import { open } from '@tauri-apps/plugin-dialog'
import { FolderPlus, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { errorMessage } from '../../services/tauri/client'
import { failoverApi } from '../../services/tauri/failover'
import { saveFailoverSettings } from '../agent-failover/useManagedTasks'

const MAX_ROOTS = 8

export function RepositoryFolders() {
  const [roots, setRoots] = useState<string[]>()
  const [pending, setPending] = useState(false)
  const [message, setMessage] = useState('')

  useEffect(() => {
    let active = true
    void failoverApi.settings()
      .then((settings) => { if (active) setRoots(settings.repositoryRoots ?? []) })
      .catch((error) => { if (active) setMessage(errorMessage(error)) })
    return () => { active = false }
  }, [])

  async function save(change: (current: string[]) => string[]) {
    setPending(true)
    setMessage('')
    try {
      const before = await failoverApi.settings()
      const repositoryRoots = change(before.repositoryRoots ?? [])
      if (await saveFailoverSettings(before, { ...before, repositoryRoots })) setRoots(repositoryRoots)
    } catch (error) {
      setMessage(errorMessage(error))
    } finally {
      setPending(false)
    }
  }

  async function add() {
    const picked = await open({ directory: true, multiple: false, title: '휴대폰에서 고를 저장소 폴더' })
    if (typeof picked !== 'string') return
    await save((current) => current.includes(picked) ? current : [...current, picked])
  }

  return (
    <section className="phone-connection-folders" aria-labelledby="phone-connection-folders-heading">
      <h3 id="phone-connection-folders-heading">휴대폰에서 고를 저장소 폴더</h3>
      <p className="muted">폴더 안의 Git 저장소가 휴대폰의 새 작업 프로젝트 목록에 표시됩니다. 휴대폰에서 작업을 시작하면 그 저장소가 PC에도 프로젝트로 추가됩니다.</p>
      {roots?.length ? (
        <ul>
          {roots.map((root) => (
            <li key={root} className="phone-connection-value">
              <code>{root}</code>
              <button type="button" className="normal-button" disabled={pending} aria-label={`${root} 폴더 제거`}
                onClick={() => void save((current) => current.filter((item) => item !== root))}>
                <X size={14} aria-hidden="true" />제거
              </button>
            </li>
          ))}
        </ul>
      ) : roots && <p className="muted">등록한 폴더가 없습니다. 지금은 PC에서 연 프로젝트만 표시됩니다.</p>}
      <button type="button" className="normal-button" disabled={pending || !roots || roots.length >= MAX_ROOTS}
        onClick={() => void add()}>
        <FolderPlus size={14} aria-hidden="true" />폴더 추가
      </button>
      {message && <p role="alert" className="negative">{message}</p>}
    </section>
  )
}
