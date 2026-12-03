import { useEffect, useRef, useState } from 'react';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import { open } from '@tauri-apps/plugin-dialog';
import { api, errorMessage, nativeAvailable } from '../services/tauri/client';
import { useWorkspace } from '../stores/workspace';

export function useWorkspaceLifecycle(onError: (message: string) => void) {
  const activeId = useWorkspace((state) => state.preferences.activeId);
  const ready = useWorkspace((state) => state.ready);
  const [opening, setOpening] = useState(false);
  const [dragging, setDragging] = useState(false);
  const openingRef = useRef(false);
  const pendingSave = useRef(Promise.resolve());

  async function add(paths?: string[]) {
    if (!nativeAvailable || openingRef.current) return;
    openingRef.current = true;
    setOpening(true);
    try {
      const picked = paths || await open({ directory: true, multiple: true, title: 'Git 프로젝트 열기' });
      const locations = typeof picked === 'string' ? [picked] : picked ?? [];
      for (const location of locations) {
        try {
          useWorkspace.getState().add(await api.add(location));
        } catch (error) {
          onError(errorMessage(error));
        }
      }
    } catch (error) {
      onError(errorMessage(error));
    } finally {
      openingRef.current = false;
      setOpening(false);
    }
  }
  const addRef = useRef(add);
  addRef.current = add;

  useEffect(() => {
    if (!nativeAvailable) {
      useWorkspace.getState().initialize([], null);
      return;
    }
    let alive = true;
    const subscriptions = [
      api.onStatus((status) => useWorkspace.getState().putStatus(status)),
      api.onRepositoryChanged(() => {
        if (!useWorkspace.getState().ready) return;
        void api.projects().then((projects) => useWorkspace.getState().include(projects)).catch(() => undefined);
      }),
      getCurrentWebview().onDragDropEvent(({ payload }) => {
        setDragging(payload.type === 'enter' || payload.type === 'over');
        if (payload.type === 'drop') void addRef.current(payload.paths);
      }),
    ];
    for (const pending of subscriptions) void pending.catch((error) => { if (alive) onError(errorMessage(error)); });
    void Promise.allSettled([api.projects(), api.load()]).then(([projects, settings]) => {
      if (!alive) return;
      if (projects.status === 'rejected') {
        onError(errorMessage(projects.reason));
        return;
      }
      if (settings.status === 'rejected') onError(errorMessage(settings.reason));
      useWorkspace.getState().initialize(projects.value, settings.status === 'fulfilled' ? settings.value : null);
      for (const repository of projects.value) {
        if (repository.id !== useWorkspace.getState().preferences.activeId) {
          void api.status(repository.id).then(useWorkspace.getState().putStatus).catch(() => undefined);
        }
      }
    });
    return () => {
      alive = false;
      for (const pending of subscriptions) void pending.then((unlisten) => unlisten(), () => undefined);
    };
  }, [onError]);

  useEffect(() => {
    if (!nativeAvailable || !ready) return;
    const refresh = () => {
      const id = useWorkspace.getState().preferences.activeId;
      if (id) void api.status(id).then(useWorkspace.getState().putStatus).catch((error) => onError(errorMessage(error)));
    };
    void api.activate(activeId).catch((error) => onError(errorMessage(error)));
    refresh();
    window.addEventListener('focus', refresh);
    return () => window.removeEventListener('focus', refresh);
  }, [activeId, ready, onError]);

  useEffect(() => {
    if (!nativeAvailable || !ready) return;
    let timer: number | undefined;
    const flush = () => {
      window.clearTimeout(timer);
      const value = useWorkspace.getState().preferences;
      pendingSave.current = pendingSave.current.then(() => api.save(value)).catch((error) => onError(errorMessage(error)));
    };
    const unlisten = useWorkspace.subscribe((state, previous) => {
      if (state.preferences === previous.preferences) return;
      window.clearTimeout(timer);
      timer = window.setTimeout(flush, 140);
    });
    window.addEventListener('blur', flush);
    flush();
    return () => {
      unlisten();
      window.removeEventListener('blur', flush);
      window.clearTimeout(timer);
    };
  }, [ready, onError]);

  useEffect(() => {
    function onKey(event: KeyboardEvent) {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === 'o') {
        event.preventDefault();
        void addRef.current();
      }
    }
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  return { add, opening, dragging };
}
