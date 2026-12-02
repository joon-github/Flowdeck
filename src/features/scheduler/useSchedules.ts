import { listen } from '@tauri-apps/api/event'
import { useEffect } from 'react'
import { create } from 'zustand'
import { scheduleApi } from '../../services/tauri/schedule'
import type { ScheduleList } from '../../services/tauri/schedule'

const store = create<{ list?: ScheduleList }>(() => ({}))

let listening: Promise<unknown> | undefined

function subscribe() {
  listening ??= listen<ScheduleList>('schedule:updated', ({ payload }) => store.setState({ list: payload }))
  return listening
}

export function useSchedules() {
  const list = store((state) => state.list)
  useEffect(() => {
    let active = true
    void subscribe().then(() => scheduleApi.list()).then((loaded) => {
      if (active && !store.getState().list) store.setState({ list: loaded })
    }).catch(() => undefined)
    return () => { active = false }
  }, [])
  return list
}
