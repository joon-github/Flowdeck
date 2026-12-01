import { PanelBottom, PanelLeft, PanelRight, PanelTop } from 'lucide-react';
import { useEffect, useRef, useState } from 'react';
import type { MouseEvent, PointerEvent as ReactPointerEvent, RefObject } from 'react';
import { createPortal } from 'react-dom';
import type { DockPosition } from '../../services/tauri/types';

export type DockPanel = 'sidebar' | 'editor' | 'terminal';

export const dockPositions = [
  { value: 'left', label: '왼쪽', Icon: PanelLeft },
  { value: 'right', label: '오른쪽', Icon: PanelRight },
  { value: 'top', label: '위쪽', Icon: PanelTop },
  { value: 'bottom', label: '아래쪽', Icon: PanelBottom },
] as const;

const controlSelector = 'button, a, select, input, textarea, summary, [role="button"], [role="tab"], [data-terminal-tab-id], [contenteditable="true"]';

function targetPosition(bounds: DOMRect, x: number, y: number): DockPosition | null {
  if (x < bounds.left || x > bounds.right || y < bounds.top || y > bounds.bottom) return null;
  if (x <= bounds.left + bounds.width / 4) return 'left';
  if (x >= bounds.right - bounds.width / 4) return 'right';
  if (y <= bounds.top + bounds.height / 4) return 'top';
  if (y >= bounds.bottom - bounds.height / 4) return 'bottom';
  return null;
}

export function usePanelDock(
  workspace: RefObject<HTMLDivElement | null>,
  workarea: RefObject<HTMLDivElement | null>,
  onDock: (panel: DockPanel, position: DockPosition) => void,
) {
  const [preview, setPreview] = useState<{ panel: DockPanel; position: DockPosition | null }>();
  const drag = useRef<AbortController | null>(null);
  const suppressClick = useRef(false);

  useEffect(() => () => drag.current?.abort(), []);

  function start(event: ReactPointerEvent<HTMLDivElement>) {
    if (!event.isPrimary || event.button !== 0 || event.defaultPrevented || drag.current) return;
    suppressClick.current = false;
    if (!(event.target instanceof Element)) return;
    const header = event.target.closest<HTMLElement>('[data-workspace-dock-header]');
    if (!header || !event.currentTarget.contains(header)) return;
    const kind = header.dataset.workspaceDockHeader;
    if (kind !== 'editor' && kind !== 'sidebar' && kind !== 'terminal') return;
    const panel: DockPanel = kind;
    const control = event.target.closest(controlSelector);
    if (control && header.contains(control) && !control.hasAttribute('data-workspace-dock-grip')) return;

    const area = panel === 'sidebar' ? workspace : workarea;
    const { pointerId, clientX: startX, clientY: startY } = event;
    const controller = new AbortController();
    drag.current = controller;
    const options = { capture: true, signal: controller.signal };
    let active = false;

    function target(event: PointerEvent) {
      const bounds = area.current?.getBoundingClientRect();
      return bounds ? targetPosition(bounds, event.clientX, event.clientY) : null;
    }

    function finish(next: DockPosition | null = null) {
      controller.abort();
      drag.current = null;
      if (!active) return;
      suppressClick.current = true;
      setPreview(undefined);
      if (next) onDock(panel, next);
    }

    window.addEventListener('pointermove', (event) => {
      if (event.pointerId !== pointerId) return;
      if (!event.buttons) {
        finish();
        return;
      }
      if (!active && Math.hypot(event.clientX - startX, event.clientY - startY) < 6) return;
      active = true;
      const position = target(event);
      setPreview((previous) => previous?.panel === panel && previous.position === position ? previous : { panel, position });
    }, options);
    window.addEventListener('pointerup', (event) => {
      if (event.pointerId === pointerId) finish(active ? target(event) : null);
    }, options);
    window.addEventListener('pointercancel', (event) => {
      if (event.pointerId === pointerId) finish();
    }, options);
    window.addEventListener('blur', () => finish(), { signal: controller.signal });
    window.addEventListener('keydown', (event) => {
      if (event.key === 'Escape' && active) {
        event.preventDefault();
        finish();
      }
    }, options);
  }

  function blockDragClick(event: MouseEvent<HTMLDivElement>) {
    if (event.detail === 0 || !suppressClick.current) return;
    suppressClick.current = false;
    event.preventDefault();
    event.stopPropagation();
  }

  const area = preview && (preview.panel === 'sidebar' ? workspace.current : workarea.current);
  const overlay = preview && area && createPortal(
    <div className="workspace-dock-preview" aria-hidden="true">
      {dockPositions.map(({ value, label, Icon }) => (
        <div className="workspace-dock-target" key={value} data-position={value} data-active={preview.position === value}>
          <span><Icon size={17} />{label}</span>
        </div>
      ))}
    </div>,
    area,
  );

  return { start, blockDragClick, overlay };
}
