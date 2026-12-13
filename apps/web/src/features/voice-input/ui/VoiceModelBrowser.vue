<script setup lang="ts">
import { computed, onBeforeUnmount, shallowRef } from 'vue';
import { Check, Download, FolderOpen, Mic, RotateCw, Search, Square, Trash2, Unplug, X } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VProgressBar, VSelect, VTag } from '../../../shared/ui/kit';
import { describeError } from '../../../shared/api/connectors/api';
import { useSettings } from '../../../shared/config/settings/store';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { cancelVoiceDownload, downloadVoiceModel, linkLocalVoiceModels, openModelTest, removeVoiceModel, removeVoiceModels, voiceModels, type VoiceCatalogEntry } from '../../../shared/lib/nativeVoice';
import type { HoldToTalkIssue, Take } from '../../../shared/lib/speechEngine';
import { pauseWakeForTest, resumeWakeAfterTest } from '../model/voiceInput';

type SortKey = 'recommended' | 'size' | 'accuracy' | 'speed';

const { t, formatBytes, formatNumber } = useI18n();
const { values, set } = useSettings();

const search = shallowRef('');
const languageFilter = shallowRef('all');
const sortBy = shallowRef<SortKey>('recommended');
const showLink = shallowRef(false);
const linkPath = shallowRef('');
const busyId = shallowRef<string | null>(null);
const actionError = shallowRef<string | null>(null);

const testingId = shallowRef<string | null>(null);
const testState = shallowRef<'idle' | 'loading' | 'listening' | 'processing'>('idle');
const testTranscript = shallowRef<string | null>(null);
const testError = shallowRef<string | null>(null);
let activeTestTake: Take | null = null;

const state = computed(() => voiceModels.value);
const activeModelId = computed(() => values.value['voice.model'] || state.value?.defaultModelId || 'handy-computer/parakeet-ultra-gguf');
const tier = computed(() => state.value?.benchmarkTier ?? 'cpu');

const allLanguages = computed(() => {
  const set = new Set<string>();
  for (const model of state.value?.catalog ?? []) {
    for (const lang of model.languages) set.add(lang);
  }
  return Array.from(set).sort();
});

const languageOptions = computed(() => [
  { value: 'all', label: t('voice.models.allLanguages') },
  ...allLanguages.value.map((code) => ({ value: code, label: code.toUpperCase() })),
]);

const sortOptions = computed(() => [
  { value: 'recommended', label: t('voice.models.sortRecommended') },
  { value: 'size', label: t('voice.models.sortSize') },
  { value: 'accuracy', label: t('voice.models.sortAccuracy') },
  { value: 'speed', label: t('voice.models.sortSpeed') },
]);

function accuracyScore(model: VoiceCatalogEntry): number {
  const acc = model.benchmark?.accuracy;
  if (!acc) return 999;
  const target = languageFilter.value !== 'all' ? languageFilter.value : values.value['voice.language'] !== 'auto' ? values.value['voice.language'] : 'en';
  return acc[target] ? acc[target].errorPercent : 999;
}

function speedScore(model: VoiceCatalogEntry): number {
  const spd = model.benchmark?.secondsPer30s;
  if (!spd) return 999;
  const val = spd[tier.value];
  return val ?? 999;
}

const filteredModels = computed(() => {
  const q = search.value.trim().toLowerCase();
  const lang = languageFilter.value;
  const list = (state.value?.catalog ?? []).filter((model) => {
    if (lang !== 'all' && !model.languages.includes(lang)) return false;
    if (!q) return true;
    return model.name.toLowerCase().includes(q) || model.id.toLowerCase().includes(q) || model.description.toLowerCase().includes(q);
  });
  return [...list].sort((a, b) => {
    if (a.id === activeModelId.value && b.id !== activeModelId.value) return -1;
    if (b.id === activeModelId.value && a.id !== activeModelId.value) return 1;
    if (sortBy.value === 'size') return a.size - b.size;
    if (sortBy.value === 'accuracy') return accuracyScore(a) - accuracyScore(b);
    if (sortBy.value === 'speed') return speedScore(a) - speedScore(b);
    if (a.recommended !== b.recommended) return a.recommended ? -1 : 1;
    if (a.installed !== b.installed) return a.installed ? -1 : 1;
    return a.name.localeCompare(b.name);
  });
});

const anyManagedInstalled = computed(
  () =>
    (state.value?.catalog ?? []).some((m) => m.installed && !m.linked) ||
    Boolean(state.value?.wake.ready) ||
    Boolean(state.value?.vad.ready),
);
const anyDownloading = computed(
  () =>
    (state.value?.catalog ?? []).some((m) => m.downloading || m.verifying) ||
    state.value?.wake.received !== null ||
    Boolean(state.value?.wake.verifying) ||
    state.value?.vad.received !== null ||
    Boolean(state.value?.vad.verifying),
);

function benchmarkLangs(model: VoiceCatalogEntry): Array<{ lang: string; grade: string; percent: number }> {
  const acc = model.benchmark?.accuracy;
  if (!acc) return [];
  const wanted = new Set<string>();
  if (languageFilter.value !== 'all' && acc[languageFilter.value]) wanted.add(languageFilter.value);
  const selectedLang = values.value['voice.language'];
  if (selectedLang && selectedLang !== 'auto' && acc[selectedLang]) wanted.add(selectedLang);
  for (const preferred of ['en', 'ru']) {
    if (acc[preferred] && wanted.size < 2) wanted.add(preferred);
  }
  if (!wanted.size) {
    const firstKey = Object.keys(acc)[0];
    if (firstKey) wanted.add(firstKey);
  }
  return Array.from(wanted).map((code) => ({
    lang: code.toUpperCase(),
    grade: acc[code]!.grade,
    percent: acc[code]!.errorPercent,
  }));
}

function speedValue(model: VoiceCatalogEntry): number | null {
  const spd = model.benchmark?.secondsPer30s;
  if (!spd) return null;
  return spd[tier.value] ?? null;
}

function percentOf(model: VoiceCatalogEntry): number {
  if (model.verifying) return 100;
  return Math.min(100, Math.floor(((model.received ?? 0) / Math.max(model.total, 1)) * 100));
}

async function runAction(id: string, fn: () => Promise<void>) {
  busyId.value = id;
  actionError.value = null;
  try {
    await fn();
  } catch (e) {
    actionError.value = describeError(e);
  } finally {
    busyId.value = null;
  }
}

function downloadWakeModel() {
  const id = state.value?.wake.id;
  if (id) void runAction(id, () => downloadVoiceModel(id));
}

function selectModel(modelId: string) {
  set('voice.model', modelId);
  const model = state.value?.catalog.find((m) => m.id === modelId);
  if (!model || !model.languages.length) return;
  const current = values.value['voice.language'];
  if (current === 'auto' && !model.supportsLanguageDetection) {
    set('voice.language', model.languages[0]!);
  } else if (current !== 'auto' && !model.languages.includes(current)) {
    set('voice.language', model.supportsLanguageDetection ? 'auto' : model.languages[0]!);
  }
}

async function removeModel(model: VoiceCatalogEntry) {
  await runAction(model.id, async () => {
    await removeVoiceModel(model.id);
    if (model.custom && model.id === activeModelId.value) {
      set('voice.model', '');
    }
  });
}

async function confirmLink() {
  if (!linkPath.value.trim()) return;
  await runAction('__link__', async () => {
    await linkLocalVoiceModels(linkPath.value.trim());
    linkPath.value = '';
    showLink.value = false;
  });
}

function stopTest() {
  if (!activeTestTake) return;
  if (testState.value === 'loading') {
    const take = activeTestTake;
    activeTestTake = null;
    testState.value = 'idle';
    take.abort();
    resumeWakeAfterTest();
    return;
  }
  testState.value = 'processing';
  activeTestTake.stop();
}

function describeTestIssue(issue: HoldToTalkIssue, errorMessage?: string): string {
  if (issue === 'denied') return t('agents.sessionView.chatTalkDenied');
  if (issue === 'offline') return t('voice.issue.offline');
  if (issue === 'downloading') return t('voice.issue.downloading');
  if (issue === 'loading') return t('voice.issue.loading');
  if (issue === 'phrase') return t('voice.issue.phrase');
  return errorMessage || t('agents.sessionView.chatTalkFailed');
}

function toggleTest(model: VoiceCatalogEntry) {
  if (testingId.value === model.id && activeTestTake) {
    stopTest();
    return;
  }
  if (activeTestTake) {
    activeTestTake.abort();
    activeTestTake = null;
  }
  pauseWakeForTest();
  testingId.value = model.id;
  testState.value = 'loading';
  testTranscript.value = null;
  testError.value = null;
  activeTestTake = openModelTest(model.id, {
    loading: () => {
      if (testingId.value === model.id) testState.value = 'loading';
    },
    listening: () => {
      if (testingId.value === model.id) testState.value = 'listening';
    },
    woke: () => undefined,
    speech: () => undefined,
    interim: (text) => {
      if (testingId.value === model.id) testTranscript.value = text;
    },
    end: (text, issue, _notice, errorMessage) => {
      activeTestTake = null;
      resumeWakeAfterTest();
      if (testingId.value !== model.id) return;
      testState.value = 'idle';
      if (issue) {
        testError.value = describeTestIssue(issue, errorMessage);
      } else {
        testTranscript.value = text || '';
      }
    },
  });
}

onBeforeUnmount(() => {
  activeTestTake?.abort();
  activeTestTake = null;
  resumeWakeAfterTest();
});
</script>

<template>
  <div class="browser" data-testid="voice-model-browser">
    <p class="hint">
      {{ t('voice.models.description', { dir: state?.dir ?? '', source: state?.benchmarkSource ?? '@handy-computer/models', tier: tier === 'accelerated' ? t('voice.models.tierGpu') : t('voice.models.tierCpu') }) }}
    </p>

    <div class="toolbar">
      <label class="search">
        <Search :size="14" />
        <VInputText v-model="search" class="search-input" :placeholder="t('voice.models.searchPlaceholder')" data-testid="voice-model-search" />
      </label>
      <VSelect v-model="languageFilter" :options="languageOptions" option-label="label" option-value="value" :aria-label="t('voice.models.languageFilter')" data-testid="voice-model-lang-filter" />
      <VSelect v-model="sortBy" :options="sortOptions" option-label="label" option-value="value" :aria-label="t('voice.models.sortLabel')" data-testid="voice-model-sort" />
      <VButton size="small" severity="secondary" :label="t('voice.models.linkLocal')" data-testid="voice-link-local-toggle" @click="showLink = !showLink">
        <template #icon><FolderOpen :size="14" /></template>
      </VButton>
    </div>

    <div v-if="showLink" class="link-box" data-testid="voice-link-box">
      <div class="link-row">
        <VInputText v-model="linkPath" class="link-input" :placeholder="t('voice.models.linkPlaceholder')" data-testid="voice-link-input" @keydown.enter="confirmLink" />
        <VButton size="small" :label="t('voice.models.linkConfirm')" :disabled="busyId === '__link__' || !linkPath.trim()" data-testid="voice-link-confirm" @click="confirmLink" />
        <VButton size="small" severity="secondary" text :label="t('voice.models.linkCancel')" @click="showLink = false" />
      </div>
      <p class="hint">{{ t('voice.models.linkHint') }}</p>
    </div>

    <VMessage v-if="actionError" class="msg" severity="error" size="small" data-testid="voice-model-error">{{ actionError }}</VMessage>

    <div class="cards" data-testid="voice-model-list">
      <div v-for="model in filteredModels" :key="model.id" class="card" :data-active="model.id === activeModelId || undefined" :data-testid="`voice-model-card-${model.id}`">
        <div class="card-head">
          <div class="card-title">
            <span class="name">{{ model.name }}</span>
            <VTag v-if="model.id === activeModelId" severity="info" :value="t('voice.models.badgeActive')" />
            <VTag v-if="model.recommended" severity="success" :value="t('voice.models.badgeRecommended')" />
            <VTag v-if="model.supportsStreaming" severity="secondary" :value="t('voice.models.badgeStreaming')" />
            <VTag v-if="model.supportsLanguageDetection" severity="secondary" :value="t('voice.models.badgeAutoLang')" />
            <VTag v-if="model.linked" severity="secondary" :value="t('voice.models.badgeLinked')" />
            <VTag v-if="model.custom" severity="secondary" :value="t('voice.models.badgeCustom')" />
          </div>
          <div class="card-actions">
            <template v-if="model.downloading || model.verifying">
              <VButton size="small" severity="secondary" :label="t('voice.models.cancel')" @click="runAction(model.id, () => cancelVoiceDownload(model.id))">
                <template #icon><X :size="14" /></template>
              </VButton>
            </template>
            <template v-else-if="model.installed">
              <VButton
                size="small"
                :severity="model.id === activeModelId ? 'secondary' : undefined"
                :label="model.id === activeModelId ? t('voice.models.selected') : t('voice.models.select')"
                :disabled="model.id === activeModelId"
                :data-testid="`voice-model-select-${model.id}`"
                @click="selectModel(model.id)"
              >
                <template v-if="model.id === activeModelId" #icon><Check :size="14" /></template>
              </VButton>
              <VButton
                size="small"
                severity="secondary"
                :label="testingId === model.id && (testState === 'listening' || testState === 'loading') ? t('voice.models.stopTest') : t('voice.models.test')"
                :disabled="testState === 'processing' && testingId === model.id"
                :data-testid="`voice-model-test-${model.id}`"
                @click="toggleTest(model)"
              >
                <template #icon>
                  <Square v-if="testingId === model.id && (testState === 'listening' || testState === 'loading')" :size="14" />
                  <Mic v-else :size="14" />
                </template>
              </VButton>
              <VButton
                size="small"
                severity="secondary"
                text
                :label="model.linked ? t('voice.models.unlink') : t('voice.models.remove')"
                :disabled="busyId === model.id"
                :data-testid="`voice-model-remove-${model.id}`"
                @click="removeModel(model)"
              >
                <template #icon>
                  <Unplug v-if="model.linked" :size="14" />
                  <Trash2 v-else :size="14" />
                </template>
              </VButton>
            </template>
            <template v-else-if="model.custom">
              <VButton
                size="small"
                severity="secondary"
                text
                :label="t('voice.models.unlink')"
                :disabled="busyId === model.id"
                :data-testid="`voice-model-remove-${model.id}`"
                @click="removeModel(model)"
              >
                <template #icon><Unplug :size="14" /></template>
              </VButton>
            </template>
            <template v-else>
              <VButton
                size="small"
                severity="secondary"
                :label="model.error ? t('voice.models.retry') : t('voice.models.download')"
                :disabled="busyId === model.id"
                :data-testid="`voice-model-download-${model.id}`"
                @click="runAction(model.id, () => downloadVoiceModel(model.id))"
              >
                <template #icon>
                  <RotateCw v-if="model.error" :size="14" />
                  <Download v-else :size="14" />
                </template>
              </VButton>
            </template>
          </div>
        </div>

        <p v-if="model.description" class="desc">{{ model.description }}</p>

        <div class="facts">
          <span>{{ formatBytes(model.size) }}</span>
          <span v-if="model.languages.length">{{ model.languages.length > 1 ? t('voice.models.languagesCount', { count: model.languages.length }) : (model.languages[0] ?? '').toUpperCase() }}</span>
          <span v-for="entry in benchmarkLangs(model)" :key="entry.lang">
            {{ t('voice.models.errorRate', { lang: entry.lang, grade: entry.grade, percent: formatNumber(entry.percent) }) }}
          </span>
          <span v-if="speedValue(model) !== null">
            {{ t('voice.models.speedPer30s', { seconds: formatNumber(speedValue(model) ?? 0) }) }}
          </span>
        </div>

        <div v-if="model.downloading || model.verifying" class="progress">
          <VProgressBar :value="percentOf(model)" :label="model.name" />
          <span class="hint">{{ model.verifying ? t('voice.models.verifying') : t('voice.models.downloading', { percent: percentOf(model) }) }}</span>
        </div>

        <VMessage v-if="model.error" class="msg" severity="warn" size="small">{{ t('voice.models.failed', { error: model.error }) }}</VMessage>

        <div v-if="testingId === model.id" class="test-output" data-testid="voice-model-test-output">
          <p v-if="testState === 'loading'" class="hint">{{ t('voice.models.testLoading') }}</p>
          <p v-else-if="testState === 'listening'" class="hint">{{ t('voice.models.testing') }}</p>
          <p v-else-if="testState === 'processing'" class="hint">{{ t('voice.models.testProcessing') }}</p>
          <VMessage v-if="testError" class="msg" severity="error" size="small">{{ testError }}</VMessage>
          <p v-else-if="testTranscript !== null" class="test-text">
            {{ testTranscript ? t('voice.models.testResult', { text: testTranscript }) : t('voice.models.testEmpty') }}
          </p>
        </div>
      </div>

      <p v-if="!filteredModels.length" class="hint">{{ t('voice.models.none') }}</p>
    </div>

    <VMessage v-if="state?.wake.error" class="msg" severity="warn" size="small">{{ t('voice.models.wakeFailed', { error: state.wake.error }) }}</VMessage>
    <VMessage v-if="state?.vad.error" class="msg" severity="warn" size="small">{{ t('voice.models.vadFailed', { error: state.vad.error }) }}</VMessage>

    <div class="footer">
      <template v-if="state && !state.wake.ready">
        <span v-if="state.wake.verifying" class="hint">{{ t('voice.models.verifying') }}</span>
        <span v-else-if="state.wake.received !== null" class="hint">{{ t('voice.models.downloading', { percent: Math.min(100, Math.floor(state.wake.received / Math.max(state.wake.bytes, 1) * 100)) }) }}</span>
        <VButton
          v-else
          size="small"
          severity="secondary"
          data-testid="voice-wake-download"
          :label="state.wake.error ? t('voice.models.retryWake') : t('voice.models.downloadWake')"
          :disabled="busyId === state.wake.id"
          @click="downloadWakeModel"
        />
      </template>
      <span class="hint">
        {{ t('voice.models.wakeStatus', { state: state?.wake.ready ? t('voice.models.wakeReady', { size: formatBytes(state.wake.bytes) }) : t('voice.models.wakeNotDownloaded', { size: formatBytes(state?.wake.bytes ?? 0) }) }) }}
      </span>
      <VButton
        size="small"
        severity="secondary"
        :label="t('voice.models.removeAll')"
        :disabled="busyId === '__all__' || anyDownloading || !anyManagedInstalled"
        data-testid="voice-models-remove"
        @click="runAction('__all__', removeVoiceModels)"
      >
        <template #icon><Trash2 :size="14" /></template>
      </VButton>
    </div>
  </div>
</template>

<style scoped>
.browser {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.toolbar {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.search {
  display: flex;
  flex: 1 1 200px;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 180px;
}

.search-input {
  width: 100%;
}

.link-box {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3);
  background: var(--vr-color-surface-sunken);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.link-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.link-input {
  flex: 1 1 200px;
  min-width: 0;
}

.cards {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  max-height: 460px;
  overflow-y: auto;
  padding-right: var(--vr-space-1);
}

.card {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3);
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.card[data-active] {
  border-color: var(--vr-color-accent);
}

.card-head {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-2);
}

.card-title {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  overflow-wrap: anywhere;
}

.name {
  min-width: 0;
  font-weight: 600;
  overflow-wrap: anywhere;
}

.msg {
  min-width: 0;
  overflow-wrap: anywhere;
}

.card-actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
}

.desc,
.hint,
.test-text {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.test-text {
  color: var(--vr-color-text);
}

.facts {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-3);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  font-variant-numeric: tabular-nums;
}

.progress {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
}

.test-output {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  padding: var(--vr-space-2);
  background: var(--vr-color-surface-sunken);
  border-radius: var(--vr-radius-sm);
}

.footer {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-2);
  padding-top: var(--vr-space-2);
  border-top: 1px solid var(--vr-color-border);
}
</style>
