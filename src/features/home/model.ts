import type { ApprovalList, ApprovalRequest, ManagedTask } from '../../services/tauri/failover'

export interface WaitingTask {
  task: ManagedTask
  requests: ApprovalRequest[]
}

export function waitingTasks(tasks: ManagedTask[], approvals: Record<string, ApprovalList>) {
  return tasks.flatMap((task): WaitingTask[] => {
    if (task.status === 'cancelled') return []
    const requests = (approvals[task.repositoryId]?.requests ?? []).filter((request) => request.taskId === task.id)
    return requests.length || task.status === 'awaiting_user' ? [{ task, requests }] : []
  }).sort((left, right) =>
    Number(right.requests.some((request) => request.questions?.length)) -
    Number(left.requests.some((request) => request.questions?.length)) ||
    right.task.updatedAt - left.task.updatedAt)
}
