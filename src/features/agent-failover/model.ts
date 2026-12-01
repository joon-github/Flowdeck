import type { ActivityPhase, ManagedTask, Provider, TaskActivity, TaskStatus, UsageState } from '../../services/tauri/failover'

export const providerLabel: Record<Provider, string> = {
  claude: 'Claude Code',
  codex: 'Codex',
  cursor: 'Cursor Agent',
}

export const taskLabel: Record<TaskStatus, string> = {
  idle: '시작 대기',
  running: '작업 진행 중',
  awaiting_user: '사용자 확인 대기',
  limit_detected: '사용량 제한 감지',
  stopping_agent: '이전 Agent 종료 중',
  preparing_context: '인계 자료 준비 중',
  switching_agent: 'Agent 선택 및 시작 중',
  paused: '일시 중지',
  waiting_for_quota: 'Agent 사용 가능 여부 확인 대기',
  completed: '실행 완료',
  cancelled: '취소됨',
  failed: '실행 중단',
}

export const activityLabel: Record<ActivityPhase, string> = {
  running: taskLabel.running,
  thinking: '생각 중',
  responding: '응답 작성 중',
  tool: '도구 실행 중',
}

export function currentActivity(task: ManagedTask, activity?: TaskActivity) {
  if (task.status === 'running' && activity?.repositoryId === task.repositoryId
      && activity.attemptId === task.attempts.at(-1)?.id) return activity
}

export const usageLabel: Record<UsageState, string> = {
  available: '사용 가능',
  exhausted: '사용량 소진',
  suspected_limit: '제한 의심',
  temporarily_limited: '일시 제한',
  unknown: '사용량 미확인',
  authentication_required: '구독 로그인 필요',
  unavailable: '설치 필요',
}

export function runningTask(task: ManagedTask) {
  return ['running', 'limit_detected', 'stopping_agent', 'preparing_context', 'switching_agent'].includes(task.status)
}


export function interactiveResume(task: ManagedTask) {
  if (runningTask(task) || task.status === 'cancelled') return
  const attempt = task.attempts.at(-1)
  const id = attempt?.sessionId
  if (!attempt || !id || !/^[a-z0-9][a-z0-9_-]{0,127}$/i.test(id)) return
  return { provider: attempt.provider, args: [attempt.provider === 'codex' ? 'resume' : '--resume', id] }
}
