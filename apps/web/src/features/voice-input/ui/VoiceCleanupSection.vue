<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { VButton, VInputText, VMessage, VSelect, VTextarea, VToggleSwitch } from '../../../shared/ui/kit';
import { useSettings } from '../../../shared/config/settings/store';
import { useI18n } from '../../../shared/lib/i18n/i18n';

const { t } = useI18n();
const { values, set } = useSettings();

const confirming = shallowRef(false);
const toggleKey = shallowRef(0);

const enabled = computed(() => values.value['voice.cleanup.enabled']);
const provider = computed({
  get: () => values.value['voice.cleanup.provider'],
  set: (v: 'anthropic_api' | 'openai_api' | 'openrouter' | 'grok' | 'custom') => set('voice.cleanup.provider', v),
});
const model = computed({
  get: () => values.value['voice.cleanup.model'],
  set: (v: string) => set('voice.cleanup.model', v),
});
const customUrl = computed({
  get: () => values.value['voice.cleanup.customUrl'],
  set: (v: string) => set('voice.cleanup.customUrl', v),
});
const sendDraftContext = computed({
  get: () => values.value['voice.cleanup.sendDraftContext'],
  set: (v: boolean) => set('voice.cleanup.sendDraftContext', v),
});
const prompt = computed({
  get: () => values.value['voice.cleanup.prompt'],
  set: (v: string) => set('voice.cleanup.prompt', v),
});

const providerOptions = computed(() => [
  { value: 'anthropic_api', label: t('voice.cleanup.provider.anthropic') },
  { value: 'openai_api', label: t('voice.cleanup.provider.openai') },
  { value: 'openrouter', label: t('voice.cleanup.provider.openrouter') },
  { value: 'grok', label: t('voice.cleanup.provider.grok') },
  { value: 'custom', label: t('voice.cleanup.provider.custom') },
]);

function toggleEnabled(next: boolean) {
  if (next && !enabled.value) {
    confirming.value = true;
    toggleKey.value += 1;
    return;
  }
  confirming.value = false;
  set('voice.cleanup.enabled', next);
}

function confirmEnable() {
  confirming.value = false;
  set('voice.cleanup.enabled', true);
}
</script>

<template>
  <div class="cleanup" data-testid="voice-cleanup-section">
    <div class="row vr-field">
      <div class="meta">
        <span class="label">{{ t('voice.cleanup.enabled.label') }}</span>
        <p class="hint">{{ t('voice.cleanup.enabled.description') }}</p>
      </div>
      <div class="control">
        <VToggleSwitch :key="`${enabled}-${toggleKey}`" :model-value="enabled" :aria-label="t('voice.cleanup.enabled.label')" data-testid="voice-cleanup-toggle" @update:model-value="toggleEnabled" />
      </div>
    </div>

    <div v-if="!enabled || confirming" class="disclosure" data-testid="voice-cleanup-disclosure">
      <VMessage severity="info" size="small">
        <div class="disclosure-body">
          <strong>{{ t('voice.cleanup.disclosureTitle') }}</strong>
          <p class="hint">{{ t('voice.cleanup.disclosureBody') }}</p>
          <div v-if="confirming" class="disclosure-actions">
            <VButton size="small" :label="t('voice.cleanup.confirmEnable')" data-testid="voice-cleanup-confirm" @click="confirmEnable" />
          </div>
        </div>
      </VMessage>
    </div>

    <template v-if="enabled">
      <div class="row vr-field">
        <div class="meta">
          <span class="label">{{ t('voice.cleanup.provider.label') }}</span>
          <p class="hint">{{ t('voice.cleanup.provider.description') }}</p>
        </div>
        <div class="control">
          <VSelect v-model="provider" :options="providerOptions" option-label="label" option-value="value" data-testid="voice-cleanup-provider" />
        </div>
      </div>

      <div v-if="provider === 'custom'" class="row vr-field">
        <div class="meta">
          <span class="label">{{ t('voice.cleanup.customUrl.label') }}</span>
          <p class="hint">{{ t('voice.cleanup.customUrl.description') }}</p>
        </div>
        <div class="control wide">
          <VInputText v-model="customUrl" :placeholder="t('voice.cleanup.customUrl.placeholder')" data-testid="voice-cleanup-url" />
        </div>
      </div>

      <div class="row vr-field">
        <div class="meta">
          <span class="label">{{ t('voice.cleanup.model.label') }}</span>
          <p class="hint">{{ t('voice.cleanup.model.description') }}</p>
        </div>
        <div class="control wide">
          <VInputText v-model="model" :placeholder="t('voice.cleanup.model.placeholder')" data-testid="voice-cleanup-model" />
        </div>
      </div>

      <div class="row vr-field">
        <div class="meta">
          <span class="label">{{ t('voice.cleanup.sendDraftContext.label') }}</span>
          <p class="hint">{{ t('voice.cleanup.sendDraftContext.description') }}</p>
        </div>
        <div class="control">
          <VToggleSwitch v-model="sendDraftContext" :aria-label="t('voice.cleanup.sendDraftContext.label')" data-testid="voice-cleanup-draft-context" />
        </div>
      </div>

      <div class="row stack">
        <span class="label">{{ t('voice.cleanup.prompt.label') }}</span>
        <p class="hint">{{ t('voice.cleanup.prompt.description') }}</p>
        <VTextarea v-model="prompt" rows="3" :placeholder="t('voice.cleanup.prompt.placeholder')" data-testid="voice-cleanup-prompt" />
      </div>
    </template>
  </div>
</template>

<style scoped>
.cleanup {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.row {
  padding: var(--vr-space-2) 0;
}

.row.stack {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.meta {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.label {
  font-weight: 600;
}

.hint {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.control {
  display: flex;
  align-items: center;
}

.control.wide {
  min-width: 260px;
}

.disclosure-body {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.disclosure-actions {
  display: flex;
  gap: var(--vr-space-2);
}
</style>
