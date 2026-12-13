<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch } from 'vue';
import { Layers, LoaderCircle, RefreshCw, Trash2 } from '../../../shared/ui/icons';
import { VButton, VMessage, VTag, vTooltip } from '../../../shared/ui/kit';
import { openUrl } from '../../../shared/api/connectors/api';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { hostText } from '../../../shared/lib/i18n/hostText';
import { isDark } from '../../../shared/ui/appearance';
import { describeError, onAppsChanged, onChannelAppended, useAction, useBerth, useOpenWorkspace } from '../../../entities/session';
import { pickedApp } from '../../../entities/app';
import { startCreateInMain } from '../../../features/new-session';
import { appCall, changeApp, readApp, type OpenedApp } from '../model/api';
import { rpcMessage, webLink, wrapperDoc, type RpcMessage } from '../model/frame';
import { mayText, scopeLabel } from '../model/labels';

const props = defineProps<{ name: string }>();

const START_MS = 5000;
const TOAST_MS = 8000;

const { t, locale } = useI18n();
const workspace = useOpenWorkspace();
const berth = useBerth();
const frame = useTemplateRef<HTMLIFrameElement>('frame');
const app = shallowRef<OpenedApp | null>(null);
const doc = shallowRef('');
const failure = shallowRef<string | null>(null);
const started = shallowRef(false);
const stalled = shallowRef(false);
const refused = shallowRef<string | null>(null);
const loads = shallowRef(0);
const changing = useAction();
const rebased = shallowRef<'done' | { conflicts: string } | null>(null);
let startTimer: ReturnType<typeof setTimeout> | undefined;
let toastTimer: ReturnType<typeof setTimeout> | undefined;
let generation = 0;

const TOKEN_NAMES = [
  '--vr-color-bg',
  '--vr-color-surface',
  '--vr-color-surface-muted',
  '--vr-color-border',
  '--vr-color-text',
  '--vr-color-text-muted',
  '--vr-color-text-subtle',
  '--vr-color-accent',
  '--vr-color-danger',
  '--vr-color-warn',
  '--vr-color-success',
  '--vr-font-sans',
  '--vr-font-mono',
  '--vr-radius-sm',
  '--vr-radius-md',
] as const;

function designTokens(): Record<string, string> {
  const style = getComputedStyle(document.documentElement);
  const tokens: Record<string, string> = {};
  for (const name of TOKEN_NAMES) {
    const value = style.getPropertyValue(name).trim();
    if (value) tokens[name] = value;
  }
  return tokens;
}

const title = computed(() => app.value?.manifest.title ?? props.name);
const may = computed(() => mayText(app.value?.manifest.permissions ?? []));
const hasPermission = (permission: string) => app.value?.manifest.permissions?.includes(permission) ?? false;
const hostContext = () => ({ theme: isDark.value ? 'dark' : 'light', locale: locale.value, displayMode: 'inline', tokens: designTokens() });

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
    loads.value++;
    startTimer = setTimeout(() => (stalled.value = !started.value), START_MS);
  } catch (error) {
    if (mine === generation) {
      app.value = null;
      failure.value = describeError(error);
    }
  }
}

const forkable = computed(() => app.value?.scope === 'default' && !app.value.fell_back);
const removable = computed(() => Boolean(app.value && app.value.scope !== 'default'));

function fork() {
  rebased.value = null;
  void changing.run(async () => {
    await changeApp({ fork: { name: props.name } });
    await load();
  });
}

function remove() {
  const opened = app.value;
  if (!opened || opened.scope === 'default') return;
  rebased.value = null;
  void changing.run(async () => {
    await changeApp({ delete: { scope: opened.scope, name: opened.name } });
    await load();
  });
}

function rebaseFork() {
  rebased.value = null;
  void changing.run(async () => {
    const reply = await changeApp({ rebase: { name: props.name } });
    rebased.value = reply.conflicts ? { conflicts: reply.conflicts } : 'done';
    if (!reply.conflicts) await load();
  });
}

function reload() {
  rebased.value = null;
  void load();
}

function resolveWithAgent(dir: string) {
  startCreateInMain({ prompt: t('apps.rebase.prompt', { name: props.name, dir }) });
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

watch(
  () =>
    [...(berth?.entities.value.agents.values() ?? [])]
      .map((a) => `${a.id}:${a.name}:${a.status}:${a.archived}`)
      .join('|'),
  () => {
    if (started.value && hasPermission('sessions.read')) post({ method: 'ui/notifications/sessions-changed', params: {} });
  },
);

watch(pickedApp, (picked) => {
  if (picked?.name === props.name) reload();
});

let stopApps: (() => void) | undefined;
let stopChannels: (() => void) | undefined;

onMounted(() => {
  window.addEventListener('message', onMessage);
  stopApps = onAppsChanged((changed) => {
    if (!changed || changed === props.name) reload();
  });
  stopChannels = onChannelAppended((channel) => {
    if (started.value && hasPermission('channels.read')) post({ method: 'ui/notifications/channels-changed', params: { channel } });
  });
  void load();
});

onBeforeUnmount(() => {
  if (started.value) post({ id: 'teardown', method: 'ui/resource-teardown', params: {} });
  window.removeEventListener('message', onMessage);
  stopApps?.();
  stopChannels?.();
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
      <VButton v-if="forkable" v-tooltip="t('apps.fork.hint')" size="small" severity="secondary" :label="t('apps.fork.action')" :loading="changing.busy.value" data-testid="app-fork" @click="fork" />
      <VButton v-if="removable" v-tooltip="t('apps.remove')" size="small" severity="danger" text :aria-label="t('apps.remove')" :loading="changing.busy.value" data-testid="app-delete" @click="remove">
        <template #icon><Trash2 :size="14" /></template>
      </VButton>
      <VButton v-tooltip="t('apps.reload')" size="small" severity="secondary" text :aria-label="t('apps.reload')" data-testid="app-reload" @click="reload">
        <template #icon><RefreshCw :size="14" /></template>
      </VButton>
    </header>
    <VMessage v-if="app?.fell_back" class="notice" severity="warn" size="small" data-testid="app-fell-back">{{ hostText(app.fell_back) }}</VMessage>
    <VMessage v-if="changing.error.value" class="notice" severity="error" size="small" data-testid="app-change-error">{{ changing.error.value }}</VMessage>
    <VMessage v-if="changing.busy.value && app?.behind" class="notice" severity="secondary" size="small" data-testid="app-rebasing">{{ t('apps.rebase.running', { name }) }}</VMessage>
    <VMessage v-else-if="rebased && rebased !== 'done'" class="notice" severity="warn" size="small" data-testid="app-rebase-conflicts">
      <span class="notice-row">{{ t('apps.rebase.conflicts', { dir: rebased.conflicts }) }}<VButton size="small" :label="t('apps.rebase.resolve')" data-testid="app-rebase-resolve" @click="resolveWithAgent(rebased.conflicts)" /></span>
    </VMessage>
    <VMessage v-else-if="rebased === 'done'" class="notice" severity="success" size="small" data-testid="app-rebased">{{ t('apps.rebase.done', { name }) }}</VMessage>
    <VMessage v-else-if="app?.behind" class="notice" severity="info" size="small" data-testid="app-behind">
      <span class="notice-row">{{ t('apps.rebase.behind', { name }) }}<VButton size="small" :label="t('apps.rebase.action')" data-testid="app-rebase" @click="rebaseFork" /></span>
    </VMessage>
    <div class="body">
      <VMessage v-if="failure" class="center" severity="error" size="small" data-testid="app-error">{{ failure }}</VMessage>
      <template v-else-if="app">
        <iframe ref="frame" :key="loads" class="frame" sandbox="allow-scripts" :srcdoc="doc" :title="title" data-testid="app-frame" />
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

.notice-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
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
