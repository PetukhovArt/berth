import { computed, onBeforeUnmount, shallowRef, watch, type ComputedRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { onHubChanged, PERSONAL_ACCESS, worktreeAccess, type AccessKind, type WorktreeAccess } from '../../../entities/session';

export type PaidByOption = { value: string; title: string; meta: string; disabled: boolean; reason: string | null; isDefault: boolean };

const KIND_META: Record<AccessKind, () => string> = {
  personal: () => t('access.paidBy.personalMeta'),
  gateway: () => t('access.paidBy.gatewayMeta'),
  service_account: () => t('access.paidBy.serviceMeta'),
};

export function usePaidBy(worktree: ComputedRef<string | null>) {
  const access = shallowRef<WorktreeAccess | null>(null);
  const picked = shallowRef<string | null>(null);
  let generation = 0;

  async function load() {
    const id = worktree.value;
    const mine = ++generation;
    if (!id) {
      access.value = null;
      return;
    }
    try {
      const next = await worktreeAccess(id);
      if (mine === generation) access.value = next;
    } catch {
      if (mine === generation) access.value = null;
    }
  }

  watch(worktree, () => void load(), { immediate: true });
  onBeforeUnmount(onHubChanged(() => void load()));

  const personalAllowed = computed(() => access.value?.policy.kinds.includes(PERSONAL_ACCESS) ?? true);

  const options = computed<PaidByOption[]>(() => {
    const current = access.value;
    if (!current) return [];
    const scope = current.policy.workspace?.name;
    const personalReason = personalAllowed.value ? null : scope ? t('access.paidBy.personalOffIn', { workspace: scope }) : t('access.paidBy.personalOff');
    const personal: PaidByOption = { value: PERSONAL_ACCESS, title: t('access.paidBy.personal'), meta: KIND_META.personal(), disabled: !personalAllowed.value, reason: personalReason, isDefault: false };
    const accounts = current.accounts.map((account) => ({ value: account.name, title: account.name, meta: KIND_META[account.kind](), disabled: false, reason: null, isDefault: account.name === current.policy.defaultAccount }));
    return [personal, ...accounts];
  });

  const shown = computed(() => options.value.length > 1 || !personalAllowed.value);

  const fallback = computed(() => {
    const current = access.value;
    const preferred = current?.policy.defaultAccount;
    if (preferred && options.value.some((option) => option.value === preferred)) return preferred;
    if (personalAllowed.value) return PERSONAL_ACCESS;
    return options.value.find((option) => !option.disabled)?.value ?? PERSONAL_ACCESS;
  });

  const chosen = computed(() => {
    const value = picked.value;
    return value && options.value.some((option) => option.value === value && !option.disabled) ? value : fallback.value;
  });

  const single = computed(() => options.value.filter((option) => !option.disabled).length <= 1);

  const requested = computed(() => (shown.value && picked.value === chosen.value ? picked.value : null));

  function pick(value: unknown) {
    if (typeof value === 'string') picked.value = value;
  }

  const chosenTitle = computed(() => options.value.find((option) => option.value === chosen.value)?.title ?? t('access.paidBy.personal'));

  return { options, shown, single, chosen, chosenTitle, requested, pick };
}
