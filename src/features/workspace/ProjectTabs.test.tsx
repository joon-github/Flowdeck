// @vitest-environment jsdom
import { act, cleanup, fireEvent, render, screen } from '@testing-library/react';
import { afterEach, expect, it, vi } from 'vitest';
import { ProjectTabs } from './ProjectTabs';
import { useWorkspace } from '../../stores/workspace';
import type { Repository } from '../../services/tauri/types';

const repo = (id: string) => ({ id, name: id, path: `/${id}`, rootPath: `/${id}`, gitDir: `/${id}/.git`, commonGitDir: `/${id}/.git`, createdAt: 0, lastOpenedAt: 0 }) as Repository;

afterEach(() => {
  cleanup();
  act(() => useWorkspace.getState().initialize([], null));
});

it('moves a dragged tab between the others and shifts the tabs it passes', () => {
  act(() => useWorkspace.getState().initialize([repo('a'), repo('b'), repo('c')], null));
  const onSelect = vi.fn();
  render(<ProjectTabs onAdd={vi.fn()} onRemove={vi.fn()} onRename={vi.fn()} onOpenFolder={vi.fn()} onSelect={onSelect}
    homeActive={false} onHome={vi.fn()} waitingCount={0} />);

  const nav = screen.getByRole('navigation', { name: '프로젝트' });
  vi.spyOn(nav, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 300, 36));
  const tab = (id: string) => nav.querySelector<HTMLElement>(`[data-project-tab-id="${id}"]`)!;
  for (const element of nav.querySelectorAll<HTMLElement>('[data-project-tab-id]')) {
    vi.spyOn(element, 'getBoundingClientRect').mockImplementation(() =>
      new DOMRect(['a', 'b', 'c'].indexOf(element.dataset.projectTabId!) * 100, 0, 100, 36));
  }
  const handle = tab('a').querySelector('.project-tab-select')!;
  const pointer = (clientX: number) => ({ pointerId: 1, button: 0, isPrimary: true, clientX, clientY: 18 });

  fireEvent.pointerDown(handle, pointer(50));
  fireEvent.pointerMove(handle, pointer(170));
  expect(tab('a').dataset.dragging).toBe('active');
  expect(tab('a').style.transform).toBe('translateX(120px)');
  expect(tab('b').style.transform).toBe('translateX(-100px)');
  expect(tab('c').style.transform).toBe('');

  fireEvent.pointerUp(handle, pointer(170));
  fireEvent.click(handle, { detail: 1 });
  expect(useWorkspace.getState().repositories.map(({ id }) => id)).toEqual(['b', 'a', 'c']);
  expect(onSelect).not.toHaveBeenCalled();
  expect(tab('b').style.transform).toBe('');
});
