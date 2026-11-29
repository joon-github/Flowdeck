import { writeText } from '@tauri-apps/plugin-clipboard-manager'
import { nativeAvailable } from '../../services/tauri/client'

export async function copyText(text: string): Promise<void> {
  if (nativeAvailable) return writeText(text)
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(text)
      return
    } catch {
      // Some native WebViews reject Clipboard API calls from the packaged app origin.
    }
  }

  const focused = document.activeElement
  const field = document.createElement('textarea')
  field.value = text
  field.readOnly = true
  field.style.position = 'fixed'
  field.style.opacity = '0'
  field.style.pointerEvents = 'none'
  document.body.append(field)

  try {
    field.select()
    if (!document.execCommand?.('copy')) throw new Error('Could not copy text to the clipboard.')
  } finally {
    field.remove()
    if (focused instanceof HTMLElement) focused.focus({ preventScroll: true })
  }
}
