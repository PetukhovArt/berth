<script setup lang="ts">
import { computed } from 'vue';
import type { CanvasRule } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VToggleSwitch, vTooltip } from '../../../shared/ui/kit';

const LOCKED: readonly string[] = ['pending', 'denied'];

const props = defineProps<{ rule: CanvasRule; busy: boolean }>();
const emit = defineEmits<{ toggle: [enabled: boolean] }>();
const { t } = useI18n();

const on = computed(() => props.rule.status === 'live');
const locked = computed(() => LOCKED.includes(props.rule.status));
const hint = computed(() => (locked.value ? t('rules.toggle.locked') : on.value ? t('rules.toggle.off') : t('rules.toggle.on')));
</script>

<template>
  <span v-tooltip="hint" class="switch">
    <VToggleSwitch :model-value="on" :disabled="locked || busy" :aria-label="hint" data-testid="rule-toggle" @update:model-value="emit('toggle', $event)" />
  </span>
</template>

<style scoped>
.switch {
  display: inline-flex;
  flex: none;
  align-items: center;
}
</style>
