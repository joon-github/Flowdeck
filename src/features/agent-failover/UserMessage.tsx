import * as Dialog from '@radix-ui/react-dialog'
import { FileText, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import { failoverApi } from '../../services/tauri/failover'
import type { OutputAttachment } from '../../services/tauri/failover'

const imagePrompt = '첨부한 이미지를 확인해 주세요.'

// The saved text ends with a count line for older views; the files themselves replace it here.
export function messageText(text: string, attachments: OutputAttachment[]) {
  const suffix = `\n\n이미지 ${attachments.length}개 첨부`
  if (!text.endsWith(suffix)) return text
  const rest = text.slice(0, -suffix.length)
  return rest === imagePrompt ? '' : rest
}

function FileChip({ name }: { name: string }) {
  return <span className="gw-terminal-message-file"><FileText size={14} aria-hidden="true" /><span>{name}</span></span>
}

function AttachmentTile({ repositoryId, taskId, file, name }: {
  repositoryId: string
  taskId: string
  file: OutputAttachment
  name: string
}) {
  const [source, setSource] = useState<string | null>(null)
  const [failed, setFailed] = useState(!file.mimeType.startsWith('image/'))
  useEffect(() => {
    if (failed) return
    let current = true
    failoverApi.readAttachment(repositoryId, taskId, file.id).then(
      (url) => { if (current) setSource(url) },
      () => { if (current) setFailed(true) },
    )
    return () => { current = false }
  }, [repositoryId, taskId, file.id, failed])

  if (failed) return <FileChip name={name} />
  return (
    <Dialog.Root>
      <Dialog.Trigger className="gw-terminal-message-image" aria-label={`${name} 크게 보기`} disabled={!source}>
        {source && <img src={source} alt={name} onError={() => setFailed(true)} />}
      </Dialog.Trigger>
      <Dialog.Portal>
        <Dialog.Overlay className="gw-terminal-dialog-overlay" />
        <Dialog.Content className="gw-terminal-image-viewer" aria-describedby={undefined}>
          <Dialog.Title className="sr-only">{name}</Dialog.Title>
          {source && <img src={source} alt={name} />}
          <Dialog.Close className="gw-terminal-image-viewer-close" aria-label="이미지 닫기"><X size={16} aria-hidden="true" /></Dialog.Close>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}

export function UserMessage({ repositoryId, taskId, text, attachments }: {
  repositoryId: string
  taskId: string
  text: string
  attachments?: OutputAttachment[]
}) {
  if (!attachments?.length) return <p className="gw-terminal-output-line" data-kind="user">{text}</p>
  const shown = messageText(text, attachments)
  return (
    <div className="gw-terminal-user-message">
      <div className="gw-terminal-message-attachments">
        {attachments.map((file, index) => (
          <AttachmentTile key={file.id} repositoryId={repositoryId} taskId={taskId} file={file}
            name={file.name || `첨부 파일 ${index + 1}`} />
        ))}
      </div>
      {shown && <p className="gw-terminal-output-line" data-kind="user">{shown}</p>}
    </div>
  )
}
