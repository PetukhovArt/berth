<script setup lang="ts">
import SettingLabel from '../../../shared/ui/SettingLabel.vue';
import { computed, onMounted, shallowRef, watch } from 'vue';
import { CheckCircle2, ChevronDown, ChevronRight, CircleDashed, Cpu, Download, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VSelect, VToggleSwitch } from '../../../shared/ui/kit';
import { describeError } from '../../../shared/api/connectors/api';
import { useSettings } from '../../../shared/config/settings/store';
import { runAction } from '../../../shared/lib/commands/registry';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import { installVoiceSetup, refreshVoiceModels, refreshVoiceSetup, unloadVoiceModel, voiceModels, voiceSetup } from '../../../shared/lib/nativeVoice';
import VoiceCleanupSection from './VoiceCleanupSection.vue';
import VoiceDictionarySection from './VoiceDictionarySection.vue';
import VoiceModelBrowser from './VoiceModelBrowser.vue';

const { t } = useI18n();
const { values, set } = useSettings();

const advancedOpen = shallowRef(false);
const unloading = shallowRef(false);
const unloadError = shallowRef<string | null>(null);
const setupBusy = shallowRef(false);
const setupChecking = shallowRef(false);
const setupError = shallowRef<string | null>(null);
const setupRebuilding = shallowRef(false);

const state = computed(() => voiceModels.value);
const setup = computed(() => voiceSetup.value);
const supported = computed(() => state.value?.supported === true);
const hasMissingPrereqs = computed(() => (setup.value?.items ?? []).some((item) => item.id !== 'engine' && !item.ready));

const SETUP_ITEM_LABELS: Record<string, PlainKey> = {
  cmake: 'voice.settings.setup.items.cmake',
  msvc: 'voice.settings.setup.items.msvc',
  xcode: 'voice.settings.setup.items.xcode',
  engine: 'voice.settings.setup.items.engine',
};

function setupItemLabel(id: string): string {
  const key = SETUP_ITEM_LABELS[id];
  return key ? t(key) : id;
}

const activeModel = computed(() => {
  const id = values.value['voice.model'] || state.value?.defaultModelId || 'handy-computer/parakeet-ultra-gguf';
  return state.value?.catalog.find((m) => m.id === id) ?? null;
});

const SYSTEM_MICROPHONE = 'system';
const microphoneKey = (id: string) => id ? `device:${id}` : SYSTEM_MICROPHONE;
const microphone = computed(() => microphoneKey(values.value['voice.microphone']));

function chooseMicrophone(value: unknown) {
  const option = microphoneOptions.value.find((candidate) => candidate.value === value);
  if (option && !option.disabled) set('voice.microphone', option.id);
}
const shortcutMode = computed({
  get: () => values.value['voice.shortcutMode'],
  set: (v: 'auto' | 'hold' | 'toggle') => set('voice.shortcutMode', v),
});
const wakePhrase = computed({
  get: () => values.value['voice.wakePhrase'],
  set: (v: string) => set('voice.wakePhrase', v),
});
const language = computed({
  get: () => values.value['voice.language'],
  set: (v: string) => set('voice.language', v),
});
const filterSilence = computed({
  get: () => values.value['voice.filterSilence'],
  set: (v: boolean) => set('voice.filterSilence', v),
});
const removeFillers = computed({
  get: () => values.value['voice.removeFillers'],
  set: (v: boolean) => set('voice.removeFillers', v),
});
const streaming = computed({
  get: () => values.value['voice.streaming'],
  set: (v: boolean) => set('voice.streaming', v),
});
const acceleration = computed({
  get: () => values.value['voice.acceleration'],
  set: (v: string) => set('voice.acceleration', v),
});
const unloadAfter = computed({
  get: () => values.value['voice.unloadAfter'],
  set: (v: 'never' | 'immediately' | '2m' | '5m' | '10m' | '15m' | '1h') => set('voice.unloadAfter', v),
});

const microphoneOptions = computed(() => {
  const devices = state.value?.microphones ?? [];
  const systemDevice = devices.find((device) => device.isDefault);
  const preferred = values.value['voice.microphone'];
  const options = [
    {
      id: '',
      value: SYSTEM_MICROPHONE,
      label: systemDevice ? t('voice.settings.microphone.systemNamed', { name: systemDevice.name }) : t('voice.settings.microphone.systemDefault'),
      disabled: false,
    },
    ...devices.map((mic) => ({ id: mic.id, value: microphoneKey(mic.id), label: mic.name, disabled: false })),
  ];
  if (preferred && !devices.some((mic) => mic.id === preferred)) {
    options.push({ id: preferred, value: microphoneKey(preferred), label: t('voice.settings.microphone.unavailable', { name: preferred }), disabled: true });
  }
  return options;
});

const shortcutModeOptions = computed(() => [
  { value: 'auto', label: t('voice.settings.shortcutMode.auto') },
  { value: 'hold', label: t('voice.settings.shortcutMode.hold') },
  { value: 'toggle', label: t('voice.settings.shortcutMode.toggle') },
]);

const languageOptions = computed(() => {
  const modelLangs = activeModel.value?.languages ?? [];
  const langs = modelLangs.length ? modelLangs : ['en', 'ru'];
  const list = langs.map((code) => ({ value: code, label: code.toUpperCase() }));
  if (!modelLangs.length || activeModel.value?.supportsLanguageDetection !== false) {
    return [{ value: 'auto', label: t('voice.settings.language.auto') }, ...list];
  }
  return list;
});

watch(
  [activeModel, languageOptions],
  ([model, options]) => {
    if (!model || !model.languages.length || !options.length) return;
    if (!options.some((opt) => opt.value === language.value)) {
      set('voice.language', options[0]!.value);
    }
  },
  { immediate: true },
);

const hardwareOptions = computed(() => [
  { value: 'auto', label: t('voice.settings.acceleration.auto') },
  { value: 'cpu', label: t('voice.settings.acceleration.cpu') },
  ...(state.value?.devices ?? []).map((dev) => ({ value: `gpu:${dev.id}`, label: `${dev.description || dev.name} (${dev.kind})` })),
]);

const unloadOptions = computed(() => [
  { value: 'never', label: t('voice.settings.unloadAfter.never') },
  { value: 'immediately', label: t('voice.settings.unloadAfter.immediately') },
  { value: '2m', label: t('voice.settings.unloadAfter.2m') },
  { value: '5m', label: t('voice.settings.unloadAfter.5m') },
  { value: '10m', label: t('voice.settings.unloadAfter.10m') },
  { value: '15m', label: t('voice.settings.unloadAfter.15m') },
  { value: '1h', label: t('voice.settings.unloadAfter.1h') },
]);

const loadedName = computed(() => {
  const id = state.value?.loadedModelId;
  if (!id) return null;
  return state.value?.catalog.find((m) => m.id === id)?.name ?? id;
});

async function unloadNow() {
  unloading.value = true;
  unloadError.value = null;
  try {
    await unloadVoiceModel();
  } catch (e) {
    unloadError.value = describeError(e);
  } finally {
    unloading.value = false;
  }
}

async function recheckSetup() {
  setupChecking.value = true;
  setupError.value = null;
  try {
    await refreshVoiceSetup();
  } catch (e) {
    setupError.value = describeError(e);
  } finally {
    setupChecking.value = false;
  }
}

async function installSetup() {
  setupBusy.value = true;
  setupError.value = null;
  setupRebuilding.value = false;
  try {
    const next = await installVoiceSetup();
    if (next.rebuilding) {
      setupRebuilding.value = true;
      runAction('app.update');
    }
  } catch (e) {
    setupError.value = describeError(e);
    await refreshVoiceSetup().catch(() => undefined);
  } finally {
    setupBusy.value = false;
  }
}

onMounted(() => {
  void refreshVoiceModels().catch(() => undefined);
  void refreshVoiceSetup().catch(() => undefined);
});
</script>

<template>
  <div class="voice-panel" data-testid="voice-settings-panel">
    <section v-if="!supported && setup?.platformSupported" class="setup-card" data-testid="voice-setup-card">
      <div class="setup-head">
        <h2>{{ t('voice.settings.setup.title') }}</h2>
        <p class="hint">{{ t('voice.settings.setup.description') }}</p>
      </div>
      <ul class="setup-list" data-testid="voice-setup-items">
        <li v-for="item in setup.items" :key="item.id" class="setup-item" :data-ready="item.ready || undefined" :data-testid="`voice-setup-item-${item.id}`">
          <CheckCircle2 v-if="item.ready" :size="15" class="setup-icon ready" />
          <CircleDashed v-else :size="15" class="setup-icon missing" />
          <div class="setup-item-body">
            <span class="setup-item-name">{{ setupItemLabel(item.id) }}</span>
            <span v-if="item.detail" class="hint">{{ item.detail }}</span>
          </div>
          <span class="setup-badge" :data-ready="item.ready || undefined">{{ t(item.ready ? 'voice.settings.setup.ready' : 'voice.settings.setup.missing') }}</span>
        </li>
      </ul>
      <div class="setup-actions">
        <VButton v-if="setup.canInstall" size="small" :label="setupBusy ? t('voice.settings.setup.installing') : t(hasMissingPrereqs ? 'voice.settings.setup.installButton' : 'voice.settings.setup.rebuildButton')" :disabled="setupBusy || setupChecking" data-testid="voice-setup-install" @click="installSetup">
          <template #icon><Download :size="13" /></template>
        </VButton>
        <VButton size="small" severity="secondary" outlined :label="t('voice.settings.setup.recheckButton')" :disabled="setupBusy || setupChecking" data-testid="voice-setup-recheck" @click="recheckSetup">
          <template #icon><RefreshCw :size="13" /></template>
        </VButton>
      </div>
      <p v-if="!setup.workingCopy" class="hint">{{ t('voice.settings.setup.releaseHint') }}</p>
      <VMessage v-if="setupRebuilding" severity="success" size="small" data-testid="voice-setup-rebuilding">{{ t('voice.settings.setup.rebuilding') }}</VMessage>
      <VMessage v-if="setupError" severity="error" size="small" data-testid="voice-setup-error">{{ setupError }}</VMessage>
    </section>
    <VMessage v-else-if="!supported" severity="info" size="small" data-testid="voice-unsupported-banner">
      {{ t('voice.settings.unsupportedBanner') }}
    </VMessage>

    <section class="section" data-testid="voice-section-audio">
      <h2>{{ t('voice.settings.sectionAudio') }}</h2>

      <div v-if="supported" class="row vr-field">
        <div class="meta">
          <SettingLabel :label="t('voice.settings.microphone.label')" :details="t('voice.settings.microphone.description')" />
        </div>
        <div class="control">
          <VSelect class="vr-bounded-select-trigger" overlay-class="vr-bounded-select" :model-value="microphone" :options="microphoneOptions" option-label="label" option-value="value" option-disabled="disabled" :aria-label="t('voice.settings.microphone.label')" data-testid="voice-microphone" @update:model-value="chooseMicrophone" />
        </div>
      </div>


      <div class="row vr-field">
        <div class="meta">
          <span class="label">{{ t('voice.settings.shortcutMode.label') }}</span>
          <p class="hint">{{ t('voice.settings.shortcutMode.description') }}</p>
        </div>
        <div class="control">
          <VSelect v-model="shortcutMode" :options="shortcutModeOptions" option-label="label" option-value="value" data-testid="voice-shortcut-mode" />
        </div>
      </div>

      <div class="row vr-field">
        <div class="meta">
          <SettingLabel :label="t('voice.setting.label')" :details="t('voice.setting.description')" />
        </div>
        <div class="control">
          <VInputText v-model="wakePhrase" data-testid="voice-wake-phrase" />
        </div>
      </div>

      <div v-if="supported" class="row vr-field">
        <div class="meta">
          <SettingLabel :label="t('voice.settings.language.label')" :details="t('voice.settings.language.description')" />
          <p v-if="activeModel && activeModel.languages.length === 1" class="hint">
            {{ t('voice.settings.language.fixedHint', { lang: (activeModel.languages[0] ?? '').toUpperCase() }) }}
          </p>
          <p v-else-if="activeModel && !activeModel.supportsLanguageDetection" class="hint">
            {{ t('voice.settings.language.manualOnlyHint') }}
          </p>
        </div>
        <div class="control">
          <VSelect v-model="language" :options="languageOptions" option-label="label" option-value="value" data-testid="voice-language" />
        </div>
      </div>

      <div v-if="supported" class="row vr-field">
        <div class="meta">
          <SettingLabel :label="t('voice.settings.filterSilence.label')" :details="t('voice.settings.filterSilence.description')" />
        </div>
        <div class="control">
          <VToggleSwitch v-model="filterSilence" :aria-label="t('voice.settings.filterSilence.label')" data-testid="voice-filter-silence" />
        </div>
      </div>

      <div v-if="supported" class="row vr-field">
        <div class="meta">
          <SettingLabel :label="t('voice.settings.removeFillers.label')" :details="t('voice.settings.removeFillers.description')" />
        </div>
        <div class="control">
          <VToggleSwitch v-model="removeFillers" :aria-label="t('voice.settings.removeFillers.label')" data-testid="voice-remove-fillers" />
        </div>
      </div>
    </section>

    <section v-if="supported" class="section" data-testid="voice-section-models">
      <h2>{{ t('voice.settings.sectionModels') }}</h2>
      <VoiceModelBrowser />
    </section>

    <section v-if="supported" class="section" data-testid="voice-section-advanced">
      <VButton class="fold-trigger" text severity="secondary" size="small" :label="t('voice.settings.sectionAdvanced')" data-testid="voice-advanced-toggle" @click="advancedOpen = !advancedOpen">
        <template #icon>
          <ChevronDown v-if="advancedOpen" :size="14" />
          <ChevronRight v-else :size="14" />
        </template>
      </VButton>

      <div v-if="advancedOpen" class="advanced-body" data-testid="voice-advanced-body">
        <div class="row vr-field">
          <div class="meta">
            <SettingLabel :label="t('voice.settings.streaming.label')" :details="t('voice.settings.streaming.description')" />
            <p v-if="filterSilence" class="hint">{{ t('voice.settings.streaming.silenceConflict') }}</p>
            <p v-else-if="activeModel && !activeModel.supportsStreaming" class="hint" data-testid="voice-streaming-unsupported">
              {{ t('voice.settings.streaming.unsupported', { name: activeModel.name }) }}
            </p>
          </div>
          <div class="control">
            <VToggleSwitch v-model="streaming" :disabled="filterSilence || Boolean(activeModel && !activeModel.supportsStreaming)" :aria-label="t('voice.settings.streaming.label')" data-testid="voice-streaming" />
          </div>
        </div>

        <div class="row vr-field">
          <div class="meta">
            <SettingLabel :label="t('voice.settings.acceleration.label')" :details="t('voice.settings.acceleration.description')" />
            <p v-if="state?.gpuUnavailableReason" class="hint" data-testid="voice-gpu-reason">
              {{ state.gpuUnavailableReason }}
            </p>
          </div>
          <div class="control">
            <VSelect v-model="acceleration" :options="hardwareOptions" option-label="label" option-value="value" data-testid="voice-acceleration" />
          </div>
        </div>

        <div class="row vr-field">
          <div class="meta">
            <SettingLabel :label="t('voice.settings.unloadAfter.label')" :details="t('voice.settings.unloadAfter.description')" />
            <p class="hint" data-testid="voice-loaded-state">
              {{ loadedName ? t('voice.settings.loadedState', { model: loadedName, backend: state?.loadedBackend ?? 'cpu' }) : t('voice.settings.notLoadedState') }}
            </p>
          </div>
          <div class="control unload-controls">
            <VSelect v-model="unloadAfter" :options="unloadOptions" option-label="label" option-value="value" data-testid="voice-unload-after" />
            <VButton size="small" severity="secondary" :label="t('voice.settings.unloadNow')" :disabled="unloading || !loadedName" data-testid="voice-unload-now" @click="unloadNow">
              <template #icon><Cpu :size="14" /></template>
            </VButton>
          </div>
        </div>
        <VMessage v-if="unloadError" severity="error" size="small">{{ unloadError }}</VMessage>
      </div>
    </section>

    <section class="section" data-testid="voice-section-dictionaries">
      <h2>{{ t('voice.settings.sectionDictionaries') }}</h2>
      <VoiceDictionarySection />
    </section>

    <section class="section" data-testid="voice-section-cleanup">
      <h2>{{ t('voice.settings.sectionCleanup') }}</h2>
      <VoiceCleanupSection />
    </section>
  </div>
</template>

<style scoped>
.voice-panel {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-5);
}

.section {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  padding-bottom: var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
}

.section:last-child {
  border-bottom: none;
}

.section h2 {
  margin: 0;
  font-size: var(--vr-font-size-title);
  font-weight: 600;
}

.row {
  padding: var(--vr-space-2) 0;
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
  overflow-wrap: anywhere;
}

.control {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.unload-controls {
  flex-wrap: wrap;
}

.fold-trigger {
  align-self: flex-start;
}

.advanced-body {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding-left: var(--vr-space-2);
}

.setup-card {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  padding: var(--vr-space-4);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  background: var(--vr-color-surface-raised);
}

.setup-head {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
}

.setup-head h2 {
  margin: 0;
  font-size: var(--vr-font-size-title);
  font-weight: 600;
}

.setup-list {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  margin: 0;
  padding: 0;
  list-style: none;
}

.setup-item {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2) var(--vr-space-3);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
  background: var(--vr-color-surface);
}

.setup-icon {
  flex: none;
}

.setup-icon.ready {
  color: var(--vr-color-success);
}

.setup-icon.missing {
  color: var(--vr-color-warning);
}

.setup-item-body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.setup-item-name {
  font-size: var(--vr-font-size-sm);
  font-weight: 500;
}

.setup-badge {
  flex: none;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-warning);
}

.setup-badge[data-ready] {
  color: var(--vr-color-success);
}

.setup-actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}
</style>
