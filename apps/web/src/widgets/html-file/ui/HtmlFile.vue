<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, shallowRef, watch } from 'vue';
import { ExternalLink, RefreshCw } from '../../../shared/ui/icons';
import { convertFileSrc, isDesktop } from '../../../bridge';
import { describeError } from '../../../shared/api/connectors/api';
import { canOpenExternal, fsOpenExternal, htmlPreviewOpen } from '../../../shared/api/fs';
import { t } from '../../../shared/lib/i18n/i18n';
import { fileNameOf } from '../../../shared/lib/markdownFiles';
import { VButton, VMessage, vTooltip } from '../../../shared/ui/kit';

const props = defineProps<{ path: string }>();

const src = shallowRef<string | null>(null);
const loading = shallowRef(false);
const requesting = shallowRef(false);
const loadFailure = shallowRef<string | null>(null);
const externalFailure = shallowRef<string | null>(null);
const frameKey = shallowRef(0);

const failure = computed(() => loadFailure.value ?? externalFailure.value);
const fileName = computed(() => fileNameOf(props.path));

let requestSeq = 0;
let reloadSeq = 0;
let active = true;

function previewUrl(base: string, entry: string, bust?: string): string {
  const raw = isDesktop ? `${convertFileSrc(base, 'berth-preview')}/${entry}` : `/__berth/preview/${base}/${entry}`;
  return bust ? `${raw}${raw.includes('?') ? '&' : '?'}t=${bust}` : raw;
}

async function load(cacheBust = false) {
  const id = ++requestSeq;
  loading.value = true;
  requesting.value = true;
  loadFailure.value = null;
  externalFailure.value = null;
  if (!cacheBust) src.value = null;
  try {
    const { base, entry } = await htmlPreviewOpen(props.path);
    if (!active || id !== requestSeq) return;
    const bust = cacheBust ? `${Date.now()}-${++reloadSeq}` : undefined;
    src.value = previewUrl(base, entry, bust);
    frameKey.value += 1;
  } catch (error) {
    if (!active || id !== requestSeq) return;
    src.value = null;
    loadFailure.value = describeError(error) || t('files.html.loadError');
    loading.value = false;
  } finally {
    if (active && id === requestSeq) requesting.value = false;
  }
}

function onFrameLoad() {
  loading.value = false;
}

function reload() {
  void load(true);
}

async function openExternal() {
  externalFailure.value = null;
  try {
    await fsOpenExternal(props.path);
  } catch (error) {
    externalFailure.value = describeError(error);
  }
}

watch(
  () => props.path,
  () => {
    void load(false);
  },
);

onMounted(() => {
  void load(false);
});

onBeforeUnmount(() => {
  active = false;
});
</script>

<template>
  <section class="html" data-testid="html-file">
    <header class="toolbar">
      <span v-tooltip="path" class="name vr-truncate" data-testid="html-name">{{ fileName }}</span>
      <span class="spacer" />
      <VButton
        v-tooltip="t('files.html.reloadTitle')"
        class="toolbar-action"
        size="small"
        severity="secondary"
        text
        :label="t('files.html.reload')"
        :disabled="requesting"
        data-testid="html-reload"
        @click="reload"
      >
        <template #icon><RefreshCw :size="14" /></template>
      </VButton>
      <VButton
        v-if="canOpenExternal"
        v-tooltip="t('files.html.openExternalTitle')"
        class="toolbar-action"
        size="small"
        severity="secondary"
        text
        :label="t('files.html.openExternal')"
        data-testid="html-open-external"
        @click="openExternal"
      >
        <template #icon><ExternalLink :size="14" /></template>
      </VButton>
    </header>

    <VMessage v-if="failure" class="note" severity="error" data-testid="html-failure">{{ failure }}</VMessage>
    <p v-if="!loadFailure && loading && !src" class="status" data-testid="html-loading">{{ t('common.loading') }}</p>

    <iframe
      v-if="src && !loadFailure"
      :key="frameKey"
      :src="src"
      :title="fileName"
      class="frame"
      sandbox="allow-scripts allow-forms allow-popups allow-modals"
      referrerpolicy="no-referrer"
      data-testid="html-frame"
      @load="onFrameLoad"
    />
  </section>
</template>

<style scoped>
.html {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-width: 0;
  min-height: 0;
  color: var(--vr-color-text);
  background: var(--vr-color-surface);
  font-size: var(--vr-font-size-sm);
}

.toolbar {
  display: flex;
  flex: none;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  padding: var(--vr-space-1) var(--vr-space-3);
  font-size: var(--vr-font-size-xs);
  border-bottom: 1px solid var(--vr-color-border);
}

.name {
  flex: 1 1 0;
  min-width: 0;
  font-family: var(--vr-font-mono);
}

.spacer {
  flex: 0 0 auto;
}

.status {
  margin: var(--vr-space-4);
  color: var(--vr-color-text-muted);
}

.note {
  flex: none;
  margin: var(--vr-space-2) var(--vr-space-3);
}

.frame {
  display: block;
  flex: 1 1 0;
  width: 100%;
  min-height: 0;
  border: 0;
  background: var(--vr-color-surface);
}

@media (pointer: coarse) {
  .toolbar-action {
    min-width: var(--vr-size-touch);
    min-height: var(--vr-size-touch);
  }
}
</style>
