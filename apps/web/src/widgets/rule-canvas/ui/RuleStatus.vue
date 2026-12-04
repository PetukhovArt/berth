<script setup lang="ts">
import { computed } from 'vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VTag, vTooltip } from '../../../shared/ui/kit';

const props = defineProps<{ status: string }>();
const { t } = useI18n();

const SEVERITY: Record<string, 'success' | 'warn' | 'danger' | 'secondary'> = { live: 'success', pending: 'warn', denied: 'danger', disabled: 'secondary' };
const known = (status: string): status is 'live' | 'pending' | 'denied' | 'disabled' => status in SEVERITY;

const label = computed(() => (known(props.status) ? t(`rules.status.${props.status}`) : props.status));
const hint = computed(() => (props.status === 'pending' || props.status === 'denied' || props.status === 'disabled' ? t(`rules.statusHint.${props.status}`) : undefined));
</script>

<template>
  <VTag v-tooltip="hint" class="rule-status" :value="label" :severity="SEVERITY[status] ?? 'secondary'" :data-status="status" data-testid="rule-status" />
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
