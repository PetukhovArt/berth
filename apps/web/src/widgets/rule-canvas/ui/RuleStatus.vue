<script setup lang="ts">
import { computed } from 'vue';
import type { RuleBadge } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VTag, vTooltip } from '../../../shared/ui/kit';

const props = defineProps<{ badge: RuleBadge | null }>();
const { t } = useI18n();

const SEVERITY: Record<string, 'success' | 'warn' | 'danger' | 'secondary'> = { live: 'success', pending: 'warn', denied: 'danger', disabled: 'secondary', draft: 'secondary' };
const known = (status: string): status is 'live' | 'pending' | 'denied' | 'disabled' | 'draft' => status in SEVERITY;

const shown = computed(() => (props.badge?.status === 'live' && props.badge.agent ? 'pending' : (props.badge?.status ?? '')));
const label = computed(() => (known(shown.value) ? t(`rules.status.${shown.value}`) : shown.value));
const hint = computed(() => {
  const badge = props.badge;
  if (badge?.off?.by === 'person') return t('rules.statusHint.offByPerson', { name: badge.off.name });
  if (badge?.off?.by === 'hub') return t('rules.statusHint.offByHub', { reason: badge.off.reason });
  if (badge?.agent && badge.status === 'live') return t('rules.statusHint.waitingOverLive', { agent: badge.agent });
  if (badge?.agent && badge.status === 'pending') return t('rules.statusHint.waitingNew', { agent: badge.agent });
  return shown.value === 'pending' || shown.value === 'denied' || shown.value === 'disabled' ? t(`rules.statusHint.${shown.value}`) : undefined;
});
</script>

<template>
  <VTag v-if="badge" v-tooltip="hint" class="rule-status" :value="label" :severity="SEVERITY[shown] ?? 'secondary'" :data-status="shown" data-testid="rule-status" />
</template>

<style scoped>
.rule-status {
  flex: none;
  padding: 0 0.45em;
  font-size: var(--vr-font-size-key);
  font-weight: 500;
  line-height: 1.5;
}
</style>
