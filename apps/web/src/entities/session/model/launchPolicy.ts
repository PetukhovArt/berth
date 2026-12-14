import { isLegacyChatKind, type Provider } from '../../../shared/api/providers';
import type { AgentKind } from './berth';

export type LaunchResolution =
  | { mode: 'chat'; provider: Provider; nativeKind: AgentKind; legacy: boolean }
  | { mode: 'unavailable'; nativeKind: AgentKind };

export function resolveLaunchChoice(preferred: string, rows: readonly Provider[]): LaunchResolution {
  const available = rows.filter((row) => row.acp && row.enabled && row.found !== false);
  const provider = available.find((row) => row.id === preferred) ?? available.find((row) => row.on_by_default);
  if (provider) return { mode: 'chat', provider, nativeKind: provider.id as AgentKind, legacy: isLegacyChatKind(provider.id) };
  return { mode: 'unavailable', nativeKind: preferred as AgentKind };
}
