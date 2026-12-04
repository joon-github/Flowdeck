import { Image, X } from 'lucide-react'
import { useEffect, useState } from 'react'
import type { ImageInput } from '../../services/tauri/failover'

export const imageTypes = ['image/png', 'image/jpeg', 'image/webp']
const mb = 1024 * 1024

export function imageDraftError(files: File[]) {
  if (files.some((file) => !imageTypes.includes(file.type))) return 'PNG, JPEG, WebP 이미지를 첨부하세요.'
  if (files.length > 100) return '이미지를 최대 100장 첨부할 수 있습니다.'
  if (files.some((file) => file.size > 5 * mb)) return '이미지 한 장은 5MB 이내여야 합니다.'
  if (files.reduce((size, file) => size + file.size, 0) > 23 * mb) return '첨부 이미지는 합계 23MB 이내여야 합니다.'
  return ''
}

export function readImage(file: File) {
  return new Promise<ImageInput>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => {
      const dataUrl = reader.result
      if (typeof dataUrl === 'string' && dataUrl.includes(',')) {
        resolve({ mimeType: file.type, data: dataUrl.slice(dataUrl.indexOf(',') + 1) })
      } else {
        reject(new Error('첨부 이미지를 읽을 수 없습니다.'))
      }
    }
    reader.onerror = () => reject(new Error('첨부 이미지를 읽을 수 없습니다.'))
    reader.readAsDataURL(file)
  })
}

export function PromptImage({ file, onRemove, disabled }: { file: File; onRemove: () => void; disabled: boolean }) {
  const [preview, setPreview] = useState('')
  useEffect(() => {
    let active = true
    setPreview('')
    void readImage(file).then(({ mimeType, data }) => {
      if (active) setPreview(`data:${mimeType};base64,${data}`)
    }).catch(() => undefined)
    return () => { active = false }
  }, [file])
  return (
    <li className="gw-terminal-prompt-image" title={file.name}>
      {preview ? <img src={preview} alt={file.name} /> : <Image size={18} aria-hidden="true" />}
      <button type="button" disabled={disabled} aria-label={`${file.name} 제거`} onClick={onRemove}>
        <X size={13} aria-hidden="true" />
      </button>
    </li>
  )
}
