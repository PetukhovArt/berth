import { shallowRef, type ShallowRef } from 'vue';
import { hasBackend, invoke } from '../../bridge';

export type Provider = { id: string; name: string; acp: boolean; enabled: boolean; command: string | null; program: string | null; args: string[] | null; built_in: boolean; on_by_default: boolean; found: boolean | null };

export type AcpProviderDraft = { id: string; name: string; command: string; args: string[] };

const providers = shallowRef<readonly Provider[]>([]);
let loading: Promise<void> | null = null;

export function reloadProviders(): Promise<void> {
  if (!hasBackend) return Promise.resolve();
  loading = invoke<Provider[]>('providers_read')
    .then((rows) => {
      providers.value = rows;
    })
    .catch(() => {
      providers.value = [];
    });
  return loading;
}

export function useProviders(): ShallowRef<readonly Provider[]> {
  if (!loading) void reloadProviders();
  return providers;
}

export async function loadedProviders(): Promise<readonly Provider[]> {
  await (loading ?? reloadProviders());
  return providers.value;
}

const IN_TERMINAL = ':terminal';

export const inTerminal = (kind: string): boolean => kind.endsWith(IN_TERMINAL);

export function enabledNativeAgent(preferred: string, rows: readonly Provider[]): string | null {
  const id = inTerminal(preferred) ? preferred.slice(0, -IN_TERMINAL.length) : preferred;
  const native = rows.filter((row) => !row.acp && row.enabled);
  return (native.find((row) => row.id === id) ?? native[0])?.id ?? null;
}

export function chatAgentFor(native: string, rows: readonly Provider[]): Provider | null {
  return rows.find((row) => row.acp && row.enabled && row.on_by_default && row.id === native) ?? null;
}

export function defaultChatAgent(preferred: string, rows: readonly Provider[]): Provider | null {
  if (inTerminal(preferred)) return null;
  const native = enabledNativeAgent(preferred, rows);
  return legacyChatAgent(preferred, rows) ?? (native ? chatAgentFor(native, rows) : null);
}

export async function setProviderEnabled(provider: Provider, enabled: boolean): Promise<void> {
  await invoke<void>('providers_write', { id: provider.id, acp: provider.acp, enabled });
  await reloadProviders();
}

export async function saveAcpProvider(draft: AcpProviderDraft): Promise<void> {
  await invoke<void>('providers_save_acp', { ...draft });
  await reloadProviders();
}

export async function removeAcpProvider(id: string): Promise<void> {
  await invoke<void>('providers_remove_acp', { id });
  await reloadProviders();
}

export function readAcpAgentLog(agent: string): Promise<string> {
  return invoke<string>('acp_agent_log', { agent });
}

const LEGACY_CHAT_KINDS: ReadonlySet<string> = new Set(['cursor', 'opencode']);

export const isLegacyChatKind = (kind: string): boolean => LEGACY_CHAT_KINDS.has(kind);

export function legacyChatAgent(kind: string, rows: readonly Provider[]): Provider | null {
  return isLegacyChatKind(kind) ? (rows.find((row) => row.acp && row.enabled && row.id === kind) ?? null) : null;
}
