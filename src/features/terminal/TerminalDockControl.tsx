import * as Popover from '@radix-ui/react-popover'
import { Check, GripVertical } from 'lucide-react'
import type { DockPosition } from '../../services/tauri/types'
import { dockPositions } from '../workspace/PanelDock'

export interface TerminalDockProps {
  position: DockPosition
  onPositionChange: (position: DockPosition) => void
}

export function TerminalDockControl({ position, onPositionChange }: TerminalDockProps) {
  return (
    <Popover.Root>
      <Popover.Trigger
        className="gw-terminal-label gw-terminal-dock-handle"
        aria-label="터미널 배치"
        title="터미널 배치 (드래그 또는 클릭)"
        data-workspace-dock-grip
      >
        <GripVertical size={13} aria-hidden="true" />
        터미널
      </Popover.Trigger>
      <Popover.Portal>
        <Popover.Content className="gw-terminal-menu gw-terminal-dock-menu" aria-label="터미널 배치" align="start" sideOffset={5}>
          {dockPositions.map(({ value, label, Icon }) => (
            <Popover.Close key={value} asChild>
              <button className="gw-terminal-menu-item" type="button" aria-pressed={position === value} onClick={() => onPositionChange(value)}>
                <Icon size={15} aria-hidden="true" />
                {label}
                {position === value && <Check size={14} aria-hidden="true" />}
              </button>
            </Popover.Close>
          ))}
        </Popover.Content>
      </Popover.Portal>
    </Popover.Root>
  )
}
