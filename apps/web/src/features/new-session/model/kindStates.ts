import { watch } from 'vue';
import { useAiAccounts, type AiKind } from '../../../shared/api/connectors/ai';
import { getClaudeProfileStatus, isClaudeProfile, refreshClaudeProfile, useProviders, type Provider } from '../../../shared/api/providers';
import { isDesktop } from '../../../bridge';
import { openSettings } from '../../../shared/model/nav';

export type KindState = 'ready' | 'missing' | 'signedOut';

const ACCOUNT_OF: Readonly<Record<string, AiKind>> = { claude: 'claude', codex: 'codex', antigravity: 'antigravity' };

export function useKindStates() {
  const ai = useAiAccounts();
  void ai.load();
  const providers = useProviders();
  watch(providers, (rows) => {
    if (!isDesktop) return;
    for (const row of rows.filter((entry) => isClaudeProfile(entry.id))) {
      void refreshClaudeProfile(row.id).catch(() => undefined);
    }
  }, { immediate: true });

  const rechecked = new Set<AiKind>();
  watch(
    ai.accounts,
    (accounts) => {
      for (const account of accounts) {
        if ((account.status !== 'signed_out' && account.status !== 'unchecked') || rechecked.has(account.kind) || !Object.values(ACCOUNT_OF).includes(account.kind)) continue;
        rechecked.add(account.kind);
        void ai.recheck(account.kind);
      }
    },
    { immediate: true },
  );

  function stateOf(provider: Provider): KindState {
    if (isClaudeProfile(provider.id)) {
      const status = getClaudeProfileStatus(provider.id);
      if (provider.found === false) return 'missing';
      return status?.signed_in || status?.gateway_configured ? 'ready' : 'signedOut';
    }
    if (provider.acp) return provider.found === false ? 'missing' : 'ready';
    const kind = ACCOUNT_OF[provider.id];
    const status = kind ? ai.accounts.value.find((account) => account.kind === kind)?.status : undefined;
    if (status === 'not_installed') return 'missing';
    if (status === 'signed_out') return 'signedOut';
    return 'ready';
  }

  function signIn(provider: Provider) {
    if (isClaudeProfile(provider.id)) return openSettings('providers');
    const kind = ACCOUNT_OF[provider.id];
    if (kind) void ai.login(kind);
  }

  return { stateOf, signIn };
}
