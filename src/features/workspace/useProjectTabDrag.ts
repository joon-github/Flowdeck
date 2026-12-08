import { useEffect, useLayoutEffect, useRef } from 'react';
import type { MouseEvent, PointerEvent } from 'react';
import { useWorkspace } from '../../stores/workspace';

type Slot = { id: string; element: HTMLElement; left: number; width: number };
type Drag = {
  id: string;
  pointerId: number;
  startX: number;
  startY: number;
  startScroll: number;
  x: number;
  active: boolean;
  frame: number;
  list: HTMLElement;
  slots: Slot[];
  from: number;
  to: number;
};
type Settle = { id: string; left: number };

const SETTLE = 'transform 160ms cubic-bezier(0.2, 0, 0, 1)';

function measure(list: HTMLElement): Slot[] {
  const origin = list.getBoundingClientRect().left - list.scrollLeft;
  return [...list.querySelectorAll<HTMLElement>('[data-project-tab-id]')].map((element) => {
    const { left, width } = element.getBoundingClientRect();
    return { id: element.dataset.projectTabId!, element, left: left - origin, width };
  });
}

function draggedLeft(drag: Drag) {
  const slot = drag.slots[drag.from];
  const last = drag.slots[drag.slots.length - 1];
  const dx = drag.x - drag.startX + drag.list.scrollLeft - drag.startScroll;
  return Math.max(0, Math.min(last.left + last.width - slot.width, slot.left + dx));
}

function layout(drag: Drag) {
  const dragged = drag.slots[drag.from];
  const left = draggedLeft(drag);
  const center = left + dragged.width / 2;
  drag.to = drag.slots.filter((slot, index) => index !== drag.from && slot.left + slot.width / 2 < center).length;
  dragged.element.style.transform = `translateX(${left - dragged.left}px)`;
  drag.slots.forEach((slot, index) => {
    if (index === drag.from) return;
    const shift = index > drag.from && index <= drag.to ? -dragged.width
      : index < drag.from && index >= drag.to ? dragged.width : 0;
    slot.element.style.transform = shift ? `translateX(${shift}px)` : '';
  });
}

function settleInto(moved: HTMLElement, slots: Slot[]) {
  moved.dataset.dragging = 'settling';
  window.setTimeout(() => {
    if (moved.dataset.dragging === 'settling') delete moved.dataset.dragging;
    for (const { element } of slots) element.style.transition = '';
  }, 180);
}

function release(list: HTMLElement, slots: Slot[]) {
  delete list.dataset.dragging;
  for (const { element } of slots) delete element.dataset.dragging;
}

// Tauri's native drag-drop handler (used for adding folders) swallows HTML5 drag events, so tabs use pointer events.
export function useProjectTabDrag(order: string) {
  const drag = useRef<Drag | null>(null);
  const settle = useRef<Settle | null>(null);
  const suppressClick = useRef(false);
  const list = useRef<HTMLElement>(null);

  useEffect(() => () => {
    if (drag.current) cancelAnimationFrame(drag.current.frame);
  }, []);

  useLayoutEffect(() => {
    const pending = settle.current;
    const nav = list.current;
    settle.current = null;
    if (!pending || !nav) return;
    const slots = measure(nav);
    for (const { element } of slots) {
      element.style.transition = 'none';
      element.style.transform = '';
    }
    const target = slots.find((slot) => slot.id === pending.id);
    if (!target) return;
    target.element.style.transform = `translateX(${pending.left - target.left}px)`;
    void target.element.offsetWidth;
    target.element.style.transition = SETTLE;
    target.element.style.transform = '';
    settleInto(target.element, slots);
  }, [order]);

  const finish = (event: PointerEvent<HTMLElement>, dropped: boolean) => {
    const current = drag.current;
    if (!current || current.pointerId !== event.pointerId) return;
    drag.current = null;
    cancelAnimationFrame(current.frame);
    if (!current.active) return;
    suppressClick.current = true;
    const { slots, from, to } = current;
    const moved = slots[from];
    if (dropped && to !== from) {
      settle.current = { id: moved.id, left: draggedLeft(current) };
      release(current.list, slots);
      useWorkspace.getState().reorder(moved.id, slots[to].id, to > from ? 'after' : 'before');
      return;
    }
    release(current.list, slots);
    for (const { element } of slots) {
      element.style.transition = SETTLE;
      element.style.transform = '';
    }
    settleInto(moved.element, slots);
  };

  const tick = () => {
    const current = drag.current;
    if (!current) return;
    const { list: nav, x } = current;
    layout(current);
    if (nav.scrollWidth <= nav.clientWidth) return;
    const { left, right } = nav.getBoundingClientRect();
    const edge = Math.min(40, (right - left) / 3);
    const step = x < left + edge ? -8 : x > right - edge ? 8 : 0;
    if (!step) return;
    const before = nav.scrollLeft;
    nav.scrollLeft += step;
    if (nav.scrollLeft !== before) current.frame = requestAnimationFrame(tick);
  };

  return {
    ref: list,
    handlers: {
      onPointerDown(event: PointerEvent<HTMLElement>) {
        if (!event.isPrimary || event.button !== 0 || drag.current) return;
        suppressClick.current = false;
        if (!(event.target instanceof Element)) return;
        const button = event.target.closest<HTMLButtonElement>('.project-tab-select');
        const id = button?.closest<HTMLElement>('[data-project-tab-id]')?.dataset.projectTabId;
        if (!button || !id || event.currentTarget.querySelectorAll('[data-project-tab-id]').length < 2) return;
        button.setPointerCapture?.(event.pointerId);
        drag.current = {
          id, pointerId: event.pointerId, startX: event.clientX, startY: event.clientY,
          startScroll: event.currentTarget.scrollLeft, x: event.clientX, active: false, frame: 0,
          list: event.currentTarget, slots: [], from: -1, to: -1,
        };
      },
      onPointerMove(event: PointerEvent<HTMLElement>) {
        const current = drag.current;
        if (!current || current.pointerId !== event.pointerId) return;
        current.x = event.clientX;
        if (!current.active) {
          if (Math.hypot(event.clientX - current.startX, event.clientY - current.startY) < 5) return;
          current.active = true;
          current.slots = measure(current.list);
          current.from = current.slots.findIndex((slot) => slot.id === current.id);
          current.to = current.from;
          current.list.dataset.dragging = '';
          for (const { element } of current.slots) element.style.transition = '';
          current.slots[current.from].element.dataset.dragging = 'active';
        }
        cancelAnimationFrame(current.frame);
        tick();
      },
      onPointerUp: (event: PointerEvent<HTMLElement>) => finish(event, true),
      onPointerCancel: (event: PointerEvent<HTMLElement>) => finish(event, false),
      onLostPointerCapture: (event: PointerEvent<HTMLElement>) => finish(event, false),
      onClickCapture(event: MouseEvent<HTMLElement>) {
        if (!suppressClick.current || event.detail === 0) return;
        suppressClick.current = false;
        event.stopPropagation();
      },
    },
  };
}
