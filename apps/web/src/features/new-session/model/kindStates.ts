import { shallowRef, watch } from 'vue';
import { useAiAccounts, type AiKind } from '../../../shared/api/connectors/ai';
import { getClaudeProfileStatus, getSubscriptionProfileStatus, isClaudeProfile, isNamedProfile, refreshClaudeProfile, refreshSubscriptionProfile, useProviders, type Provider } from '../../../shared/api/providers';
import { isDesktop } from '../../../bridge';
import { openSettings } from '../../../shared/model/nav';

export type KindState = 'ready' | 'missing' | 'signedOut' | 'checking' | 'unverified';

const ACCOUNT_OF: Readonly<Record<string, AiKind>> = { claude: 'claude', codex: 'codex', grok: 'grok_build', antigravity: 'antigravity' };

export function useKindStates() {
  const ai = useAiAccounts();
  void ai.load();
  const providers = useProviders();
  const checked = shallowRef(new Set<string>());
  const checking = new Set<string>();
  watch(providers, (rows) => {
    if (!isDesktop) return;
    for (const row of rows.filter((entry) => isNamedProfile(entry.id))) {
      if (checking.has(row.id)) continue;
      checking.add(row.id);
      const refresh = isClaudeProfile(row.id) ? refreshClaudeProfile : refreshSubscriptionProfile;
      void refresh(row.id).catch(() => undefined).finally(() => {
        checking.delete(row.id);
        checked.value = new Set(checked.value).add(row.id);
      });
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
    if (provider.found === false) return 'missing';
    if (!isDesktop) return 'ready';
    if (isNamedProfile(provider.id)) {
      const claude = isClaudeProfile(provider.id) ? getClaudeProfileStatus(provider.id) : undefined;
      const status = claude ?? getSubscriptionProfileStatus(provider.id);
      if (!status) return checked.value.has(provider.id) ? 'unverified' : 'checking';
      return status.signed_in || claude?.gateway_configured ? 'ready' : 'signedOut';
    }
    const kind = ACCOUNT_OF[provider.id];
    if (!kind) return 'ready';
    if (ai.pending.value[kind]) return 'checking';
    const status = ai.accounts.value.find((account) => account.kind === kind)?.status;
    if (status === 'not_installed') return 'missing';
    if (status === 'signed_out') return 'signedOut';
    return 'ready';
  }

  function signIn(provider: Provider) {
    if (isNamedProfile(provider.id)) return openSettings('providers');
    const kind = ACCOUNT_OF[provider.id];
    if (kind) void ai.login(kind);
  }

  return { stateOf, signIn };
}
