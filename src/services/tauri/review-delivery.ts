import { invoke } from '@tauri-apps/api/core'
import type { ManagedTask, Provider } from './failover'

export const reviewPromptByteLimit = 12_000

export type ReviewDeliveryTarget =
  | { type: 'existing'; taskId: string; provider: Provider }
  | { type: 'new'; provider: Provider }
  | { type: 'auto' }

export function deliverDiffReview(repositoryId: string, worktreePath: string, prompt: string, target: ReviewDeliveryTarget) {
  return invoke<ManagedTask>('deliver_diff_review', { repositoryId, worktreePath, prompt, target })
}
