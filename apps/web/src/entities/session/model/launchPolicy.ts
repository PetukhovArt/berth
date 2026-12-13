import { defaultChatAgent, enabledNativeAgent, inTerminal, legacyChatAgent, type Provider } from '../../../shared/api/providers';
import type { AgentKind } from './berth';

export type LaunchResolution =
  | { mode: 'shell' }
  | { mode: 'chat'; provider: Provider; nativeKind: AgentKind; legacy: boolean }
  | { mode: 'terminal'; nativeKind: AgentKind; explicitTerminal: boolean };

export function resolveLaunchChoice(preferred: string, rows: readonly Provider[]): LaunchResolution {
  if (preferred === 'terminal') return { mode: 'shell' };
  const legacy = legacyChatAgent(preferred, rows);
  const chat = defaultChatAgent(preferred, rows);
  const nativeKind = (enabledNativeAgent(preferred, rows) ?? 'claude') as AgentKind;
  if (chat) return { mode: 'chat', provider: chat, nativeKind, legacy: !!legacy };
  return { mode: 'terminal', nativeKind, explicitTerminal: inTerminal(preferred) };
}
