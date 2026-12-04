import { ask } from '@tauri-apps/plugin-dialog'

/** Asks before a task starts in a new worktree beside the Agent already working in the checkout. */
export function confirmParallelRun() {
  return ask(
    '이 프로젝트에서 다른 Agent가 작업 중입니다.\n\n새 Worktree와 브랜치를 만들어 동시에 실행할까요? 커밋하지 않은 변경은 새 Worktree에 포함되지 않습니다.',
    { title: '동시에 실행', kind: 'info', okLabel: '새 Worktree에서 실행', cancelLabel: '취소' },
  )
}
