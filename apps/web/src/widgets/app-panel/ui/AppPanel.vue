<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch } from 'vue';
import { Layers, LoaderCircle, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VMessage, VTag, vTooltip } from '../../../shared/ui/kit';
import { openUrl } from '../../../shared/api/connectors/api';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { hostText } from '../../../shared/lib/i18n/hostText';
import { isDark } from '../../../shared/ui/appearance';
import { describeError, useOpenWorkspace } from '../../../entities/session';
import { appCall, readApp, type OpenedApp } from '../model/api';
import { rpcMessage, webLink, wrapperDoc, type RpcMessage } from '../model/frame';
import { mayText, scopeLabel } from '../model/labels';

const props = defineProps<{ name: string }>();

const START_MS = 5000;
const TOAST_MS = 8000;

const { t, locale } = useI18n();
const workspace = useOpenWorkspace();
const frame = useTemplateRef<HTMLIFrameElement>('frame');
const app = shallowRef<OpenedApp | null>(null);
const doc = shallowRef('');
const failure = shallowRef<string | null>(null);
const started = shallowRef(false);
const stalled = shallowRef(false);
const refused = shallowRef<string | null>(null);
let startTimer: ReturnType<typeof setTimeout> | undefined;
let toastTimer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;

const title = computed(() => app.value?.manifest.title ?? props.name);
const may = computed(() => mayText(app.value?.manifest.permissions ?? []));
const hostContext = () => ({ theme: isDark.value ? 'dark' : 'light', locale: locale.value, displayMode: 'inline' });

function post(message: Record<string, unknown>) {
  frame.value?.contentWindow?.postMessage({ jsonrpc: '2.0', ...message }, '*');
}

async function load() {
  const mine = ++generation;
  clearTimeout(startTimer);
  failure.value = null;
  started.value = false;
  stalled.value = false;
  refused.value = null;
  try {
    const opened = await readApp(props.name, workspace.value);
    if (mine !== generation) return;
    app.value = opened;
    doc.value = wrapperDoc(opened.html);
    startTimer = setTimeout(() => (stalled.value = !started.value), START_MS);
  } catch (error) {
    if (mine === generation) {
      app.value = null;
      failure.value = describeError(error);
    }
  }
}

function showRefusal(text: string) {
  refused.value = text;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (refused.value = null), TOAST_MS);
}

async function answer(message: RpcMessage): Promise<unknown> {
  const params = message.params ?? {};
  switch (message.method) {
    case 'ui/initialize':
      started.value = true;
      stalled.value = false;
      return { protocolVersion: '2026-01-26', hostInfo: { name: 'Berth', version: '1' }, hostCapabilities: { openLinks: {}, serverTools: {} }, hostContext: hostContext() };
    case 'tools/call': {
      const opened = app.value;
      if (!opened || typeof params.name !== 'string') throw new Error(t('apps.badCall'));
      const result = await appCall(opened.app_ref, params.name, params.arguments);
      return { content: [{ type: 'text', text: JSON.stringify(result) }], structuredContent: result };
    }
    case 'ui/open-link': {
      const url = webLink(params.url);
      if (!url) throw new Error(t('apps.badLink'));
      await openUrl(url);
      return {};
    }
    default:
      return undefined;
  }
}

async function onMessage(event: MessageEvent) {
  const target = frame.value?.contentWindow;
  if (!target || event.source !== target) return;
  const message = rpcMessage(event.data);
  if (!message || message.id === undefined) return;
  const mine = generation;
  try {
    const result = await answer(message);
    if (mine !== generation) return;
    if (result === undefined) post({ id: message.id, error: { code: -32601, message: `${message.method} is not supported` } });
    else post({ id: message.id, result });
  } catch (error) {
    if (mine !== generation) return;
    const text = hostText(describeError(error));
    if (message.method === 'tools/call') showRefusal(text);
    post({ id: message.id, error: { code: -32000, message: text } });
  }
}

watch([isDark, locale], () => {
  if (started.value) post({ method: 'ui/notifications/host-context-changed', params: hostContext() });
});

onMounted(() => {
  window.addEventListener('message', onMessage);
  void load();
});

onBeforeUnmount(() => {
  if (started.value) post({ id: 'teardown', method: 'ui/resource-teardown', params: {} });
  window.removeEventListener('message', onMessage);
  clearTimeout(startTimer);
  clearTimeout(toastTimer);
});
</script>

<template>
  <section class="app" data-testid="app-panel" :data-app="name" :data-started="started">
    <header class="bar">
      <Layers :size="14" class="glyph" />
      <span class="title">{{ title }}</span>
      <VTag v-if="app" :value="scopeLabel(app.scope)" severity="secondary" rounded data-testid="app-scope" />
      <span v-tooltip="may" class="may" data-testid="app-may">{{ may }}</span>
      <VButton v-tooltip="t('apps.reload')" size="small" severity="secondary" text :aria-label="t('apps.reload')" data-testid="app-reload" @click="load">
        <template #icon><RefreshCw :size="14" /></template>
      </VButton>
    </header>
    <VMessage v-if="app?.fell_back" class="notice" severity="warn" size="small" data-testid="app-fell-back">{{ hostText(app.fell_back) }}</VMessage>
    <div class="body">
      <VMessage v-if="failure" class="center" severity="error" size="small" data-testid="app-error">{{ failure }}</VMessage>
      <template v-else-if="app">
        <iframe ref="frame" :key="doc" class="frame" sandbox="allow-scripts" :srcdoc="doc" :title="title" data-testid="app-frame" />
        <div v-if="!started" class="cover" role="status" data-testid="app-state">
          <VMessage v-if="stalled" severity="error" size="small" data-testid="app-stalled">{{ t('apps.stalled') }}</VMessage>
          <template v-else>
            <p class="muted"><LoaderCircle :size="14" class="spin" />{{ t('apps.opening') }}</p>
            <p class="muted">{{ t('apps.sandbox') }}</p>
          </template>
        </div>
      </template>
      <p v-else class="center muted"><LoaderCircle :size="14" class="spin" />{{ t('apps.opening') }}</p>
      <VMessage v-if="refused" class="toast" severity="error" size="small" data-testid="app-refused">{{ refused }}</VMessage>
    </div>
  </section>
</template>

<style scoped>
.app {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-height: 0;
}

.bar {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-1) var(--vr-space-3);
  background: var(--vr-color-surface);
  border-bottom: 1px solid var(--vr-color-border);
}

.glyph {
  flex: none;
  color: var(--vr-color-text-muted);
}

.title {
  overflow: hidden;
  font-weight: 600;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.may {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
  white-space: nowrap;
  text-overflow: ellipsis;
}

.notice {
  flex: none;
  margin: var(--vr-space-2) var(--vr-space-3) 0;
}

.body {
  position: relative;
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
}

.frame {
  flex: 1;
  width: 100%;
  min-height: 0;
  border: 0;
}

.cover {
  position: absolute;
  inset: 0;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-5);
  text-align: center;
  background: var(--vr-color-canvas);
}

.center {
  margin: auto;
}

.muted {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  margin: 0;
  color: var(--vr-color-text-muted);
}

.toast {
  position: absolute;
  right: var(--vr-space-3);
  bottom: var(--vr-space-3);
  left: var(--vr-space-3);
}

.spin {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}
</style>
