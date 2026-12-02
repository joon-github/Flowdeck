import * as Dialog from '@radix-ui/react-dialog'
import { X } from 'lucide-react'
import type { ReactNode } from 'react'

interface Props {
  open: boolean
  onClose: () => void
  title: string
  description: string
  action: string
  disabled: boolean
  onSubmit: () => void
  children: ReactNode
  className?: string
  danger?: boolean
}

export function GitActionDialog({ open, onClose, title, description, action, disabled, onSubmit, children, className, danger }: Props) {
  return (
    <Dialog.Root open={open} onOpenChange={(next) => { if (!next) onClose() }}>
      <Dialog.Portal>
        <Dialog.Overlay className="gw-git-dialog-overlay" />
        <Dialog.Content className={className ? `gw-git-dialog ${className}` : 'gw-git-dialog'}>
          <div className="gw-git-dialog__heading">
            <Dialog.Title>{title}</Dialog.Title>
            <Dialog.Close asChild>
              <button type="button" className="gw-git-icon" aria-label="Close"><X size={17} /></button>
            </Dialog.Close>
          </div>
          <Dialog.Description>{description}</Dialog.Description>
          <form onSubmit={(event) => {
            event.preventDefault()
            if (!disabled) onSubmit()
          }}>
            {children}
            <div className="gw-git-dialog__footer">
              <Dialog.Close asChild><button type="button">Cancel</button></Dialog.Close>
              <button type="submit" disabled={disabled} data-danger={danger || undefined}>{action}</button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
