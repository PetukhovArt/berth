<script setup lang="ts">
import { computed, shallowRef, useId, useTemplateRef } from 'vue';
import { Info } from './icons';
import { VPopover, VTag, VIconButton } from './kit';
import { useI18n } from '../lib/i18n/i18n';
import { hasBackend } from '../../bridge';
import type { SettingScope } from '../config/settings/schema';

const props = defineProps<{ label: string; details?: string; fieldId?: string; settingKey?: string; scope?: SettingScope; restart?: boolean }>();
const SCOPE_SEVERITY: Record<SettingScope, 'secondary' | 'info' | 'contrast'> = {
  client: 'secondary',
  host: 'info',
  daemon: 'info',
  agentKind: 'contrast',
  workspace: 'info',
  org: 'contrast',
  orgWorkspace: 'contrast',
};
const resolvedScope = computed<SettingScope | undefined>(() => {
  if (props.scope === 'client' && props.settingKey && hasBackend) return 'host';
  return props.scope;
});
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
    <span class="label-text">
      <label v-if="fieldId" :for="fieldId">{{ label }}</label>
      <span v-else>{{ label }}</span>
      <VTag v-if="resolvedScope" class="badge" :value="t(`settings.scope.${resolvedScope}`)" :severity="SCOPE_SEVERITY[resolvedScope]" rounded :data-testid="settingKey ? `setting-scope-${settingKey}` : 'setting-scope'" />
      <VTag v-if="restart" class="badge" :value="t('settings.restartRequired')" severity="warn" rounded :data-testid="settingKey ? `setting-restart-${settingKey}` : 'setting-restart'" />
    </span>
    <VIconButton
      v-if="hint"
      :tip="hint"
      type="button"
      class="info vr-touch-target"
      :label="t('settings.detailsFor', { label })"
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
    </VIconButton>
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
  flex-wrap: nowrap;
  align-items: center;
  gap: var(--vr-space-1);
  min-width: 0;
  font-weight: 600;
}

.label-text {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
  flex: 0 1 auto;
  min-width: 0;
}

.badge {
  flex: none;
  font-size: var(--vr-font-size-2xs);
  font-weight: 500;
  white-space: nowrap;
}

.label-text > :is(label, span) {
  min-width: 0;
  overflow-wrap: break-word;
}

.info {
  flex: none;
  color: var(--vr-color-text-muted);
}

:root[data-vr-viewport='phone'] .setting-label {
  gap: 2px;
  font-size: var(--vr-font-size-label);
  font-weight: 500;
  line-height: 1.3;
}

:root[data-vr-viewport='phone'] .label-text {
  display: inline;
  flex: 1 1 auto;
  min-width: 0;
  overflow-wrap: break-word;
}

:root[data-vr-viewport='phone'] .label-text > .badge {
  display: inline-flex;
  vertical-align: middle;
  margin-inline-start: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .info {
  flex: none;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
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