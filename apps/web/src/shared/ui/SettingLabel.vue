<script setup lang="ts">
import { computed, shallowRef, useId, useTemplateRef } from 'vue';
import { Info } from './icons';
import { VButton, VPopover, vTooltip } from './kit';
import { useI18n } from '../lib/i18n/i18n';

const props = defineProps<{ label: string; details?: string; fieldId?: string; settingKey?: string }>();
const { t } = useI18n();
const panel = useTemplateRef<InstanceType<typeof VPopover>>('panel');
const shown = shallowRef(false);
const detailsId = useId();
const hint = computed(() => {
  const text = props.details?.trim();
  return text && text !== props.label.trim() ? { value: text, class: 'vr-setting-hint', autoHide: false } : undefined;
});

function moveHint(event: FocusEvent | KeyboardEvent, visible = false) {
  event.currentTarget?.dispatchEvent(new MouseEvent(visible ? 'mouseenter' : 'mouseleave'));
}

function close(event: KeyboardEvent) {
  moveHint(event);
  if (!shown.value) return;
  event.stopPropagation();
  panel.value?.hide();
}
</script>

<template>
  <div class="setting-label">
    <label v-if="fieldId" :for="fieldId">{{ label }}</label>
    <span v-else>{{ label }}</span>
    <VButton
      v-if="hint"
      v-tooltip="hint"
      type="button"
      size="small"
      text
      severity="secondary"
      class="info"
      :aria-label="t('settings.detailsFor', { label })"
      aria-haspopup="dialog"
      :aria-expanded="shown"
      :aria-controls="shown ? detailsId : undefined"
      data-testid="setting-info"
      @focus="moveHint($event, true)"
      @blur="moveHint($event)"
      @keydown.esc="close"
      @click="panel?.toggle($event)"
    >
      <template #icon><Info :size="14" aria-hidden="true" /></template>
    </VButton>
    <VPopover v-if="hint" ref="panel" :id="detailsId" :aria-label="t('settings.detailsFor', { label })" @show="shown = true" @hide="shown = false">
      <div class="details" data-testid="setting-info-details">
        <p>{{ hint.value }}</p>
        <code v-if="settingKey">{{ settingKey }}</code>
      </div>
    </VPopover>
  </div>
</template>

<style scoped>
.setting-label {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  min-width: 0;
  font-weight: 600;
}

.setting-label > :is(label, span) {
  min-width: 0;
  overflow-wrap: anywhere;
}

.info {
  flex: none;
  color: var(--vr-color-text-muted);
}

.details {
  max-inline-size: min(23rem, calc(100vw - 3rem));
  font-size: var(--vr-font-size-xs);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.details p {
  margin: 0;
}

.details code {
  display: block;
  margin-top: var(--vr-space-2);
  color: var(--vr-color-text-muted);
}
</style>