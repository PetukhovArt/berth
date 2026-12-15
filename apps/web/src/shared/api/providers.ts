import { shallowRef, type ShallowRef } from 'vue';
import { hasBackend, invoke } from '../../bridge';

export type Provider = { id: string; name: string; acp: boolean; enabled: boolean; command: string | null; program: string | null; args: string[] | null; built_in: boolean; on_by_default: boolean; found: boolean | null };

const OFFERED_AGENT_IDS: ReadonlySet<string> = new Set(['claude', 'codex', 'grok', 'antigravity']);

export function isOfferedProvider(provider: Provider): boolean {
  return OFFERED_AGENT_IDS.has(provider.id) || (provider.acp && !provider.built_in);
}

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
