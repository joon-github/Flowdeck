import type { AgentUsage, FailoverSettings, Provider } from '../../services/tauri/failover'
import type { AgentCheck } from '../../services/tauri/setup'

export type AgentState = 'checking' | 'missing' | 'login' | 'ready'

export function agentState(check: AgentCheck | undefined, usage: AgentUsage | undefined): AgentState {
  if (!check) return 'checking'
  if (!check.installed) return 'missing'
  if (!usage) return 'checking'
  if (usage.state === 'unavailable') return 'missing'
  if (usage.state === 'authentication_required' || usage.authenticated === false) return 'login'
  return 'ready'
}

/** Auto Agent runs the Agents that are signed in, in the order the user set. */
export function recommendedSettings(settings: FailoverSettings, ready: Provider[]): FailoverSettings {
  return { ...settings, enabled: true, enabledProviders: settings.priority.filter((provider) => ready.includes(provider)) }
}

export function autoAgentReady(settings: FailoverSettings | undefined, ready: Provider[]) {
  return Boolean(settings?.enabled) && ready.length > 0 && ready.every((provider) => settings!.enabledProviders.includes(provider))
}

export const loginCommand: Record<Provider, string> = {
  claude: 'claude auth login',
  codex: 'codex login',
  cursor: 'cursor-agent login',
}
