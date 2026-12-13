<script setup lang="ts">
import { shallowRef, useId } from 'vue';
import { VDialog, VMessage, VSelect } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import { acpGetConfig, describeError, setConfigOption, type AcpAgentConfig, type AcpConfigOption } from '../../../entities/session';

const MODE_NAMES: Readonly<Record<string, PlainKey>> = {
  default: 'chat.mode.default',
  acceptEdits: 'chat.mode.acceptEdits',
  plan: 'chat.mode.plan',
  bypassPermissions: 'chat.mode.bypassPermissions',
  auto: 'chat.mode.auto',
};

const props = defineProps<{ agentId: string }>();

const { t } = useI18n();
const baseId = useId();
const visible = shallowRef(false);
const loading = shallowRef(false);
const savingId = shallowRef<string | null>(null);
const error = shallowRef<string | null>(null);
const config = shallowRef<AcpAgentConfig | null>(null);

async function load() {
  loading.value = true;
  error.value = null;
  try {
    config.value = await acpGetConfig(props.agentId);
  } catch (e) {
    error.value = describeError(e);
  } finally {
    loading.value = false;
  }
}

async function open() {
  config.value = null;
  error.value = null;
  visible.value = true;
  await load();
}

async function choose(id: string, value: string) {
  if (savingId.value) return;
  savingId.value = id;
  error.value = null;
  try {
    await setConfigOption(props.agentId, id, value);
    if (config.value) {
      config.value = {
        ...config.value,
        options: config.value.options.map((o) => (o.id === id ? { ...o, current: value } : o)),
      };
    }
  } catch (e) {
    error.value = describeError(e);
  } finally {
    savingId.value = null;
  }
}

function formatGapSetting(setting: string): string {
  const spaced = setting.replace(/_/g, ' ').trim();
  return spaced ? spaced.charAt(0).toUpperCase() + spaced.slice(1) : setting;
}

function choicesFor(opt: AcpConfigOption) {
  if (opt.category !== 'Mode') return opt.choices;
  return opt.choices.map((c) => {
    const key = MODE_NAMES[c.value];
    return key ? { ...c, name: t(key) } : c;
  });
}

function onPanelEscape(event: KeyboardEvent) {
  if (document.querySelector('.p-select-overlay')) return;
  event.stopPropagation();
  visible.value = false;
}

defineExpose({ open });
</script>

<template>
  <VDialog v-model:visible="visible" modal :header="t('chat.config.title')" :style="{ width: 'min(520px, 92vw)' }" data-testid="chat-config-dialog">
    <div class="panel" @keydown.escape="onPanelEscape">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <div v-if="loading && !config" class="empty" data-testid="chat-config-loading">{{ t('common.loading') }}</div>
      <template v-else-if="config">
        <div v-if="config.options.length" class="section" data-testid="chat-config-options">
          <div v-for="opt in config.options" :key="opt.id" class="field">
            <label :for="`${baseId}-${opt.id}`" class="label">{{ opt.name }}</label>
            <VSelect
              :input-id="`${baseId}-${opt.id}`"
              :model-value="opt.current"
              :options="choicesFor(opt)"
              :disabled="savingId === opt.id"
              option-label="name"
              option-value="value"
              :data-testid="`chat-config-opt-${opt.id}`"
              @update:model-value="(val: string) => void choose(opt.id, val)"
            />
          </div>
        </div>
        <div v-if="config.gaps.length" class="section" data-testid="chat-config-gaps">
          <h4 class="heading">{{ t('chat.config.gapsHeading') }}</h4>
          <div v-for="gap in config.gaps" :key="gap.setting" class="gap">
            <span class="gap-name">{{ formatGapSetting(gap.setting) }}</span>
            <span class="gap-reason">{{ gap.reason }}</span>
          </div>
        </div>
        <div v-if="!config.options.length && !config.gaps.length" class="empty" data-testid="chat-config-empty">{{ t('common.noResults') }}</div>
        <p class="note">{{ t('chat.config.terminalNote') }}</p>
      </template>
    </div>
  </VDialog>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-4);
}

.section {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.field {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
}

.label {
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.heading {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
  text-transform: uppercase;
}

.gap {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  padding: var(--vr-space-2) var(--vr-space-3);
  background: var(--vr-color-surface-sunken);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.gap-name {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  color: var(--vr-color-text);
}

.gap-reason {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.note {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.empty {
  padding: var(--vr-space-4);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
  text-align: center;
}
</style>
