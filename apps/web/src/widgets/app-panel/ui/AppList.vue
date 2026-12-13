<script setup lang="ts">
import { onBeforeUnmount, onMounted, shallowRef } from 'vue';
import { Copy, Layers, RefreshCw, Trash2 } from '../../../shared/ui/icons';
import { VButton, VMessage, VRowButton, VTag, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { hostText } from '../../../shared/lib/i18n/hostText';
import { describeError, onAppsChanged, useAction, useOpenWorkspace } from '../../../entities/session';
import { openApp } from '../../../entities/app';
import { changeApp, listApps, type ListedApp } from '../model/api';
import { scopeLabel } from '../model/labels';

const workspace = useOpenWorkspace();
const apps = shallowRef<ListedApp[] | null>(null);
const failure = shallowRef<string | null>(null);
const deleting = useAction();

async function load() {
  failure.value = null;
  try {
    apps.value = await listApps(workspace.value);
  } catch (error) {
    failure.value = describeError(error);
  }
}

function copyAsk() {
  void navigator.clipboard.writeText(t('apps.empty.ask'));
}

function remove(app: ListedApp) {
  if (app.scope === 'default') return;
  void deleting.run(async () => {
    await changeApp({ delete: { scope: app.scope, name: app.name } });
    await load();
  });
}

let stopApps: (() => void) | undefined;
onMounted(() => {
  void load();
  stopApps = onAppsChanged(() => void load());
});
onBeforeUnmount(() => stopApps?.());
</script>

<template>
  <section class="list" data-testid="app-list">
    <header class="bar">
      <Layers :size="14" class="glyph" />
      <span class="title">{{ t('apps.title') }}</span>
      <VButton v-tooltip="t('apps.reload')" size="small" severity="secondary" text :aria-label="t('apps.reload')" data-testid="app-list-reload" @click="load">
        <template #icon><RefreshCw :size="14" /></template>
      </VButton>
    </header>
    <VMessage v-if="failure || deleting.error.value" class="pad" severity="error" size="small" data-testid="app-list-error">{{ failure ?? deleting.error.value }}</VMessage>
    <div v-else-if="apps && !apps.length" class="empty" data-testid="app-list-empty">
      <p class="muted">{{ t('apps.empty.text') }}</p>
      <pre class="ask">{{ t('apps.empty.ask') }}</pre>
      <VButton size="small" severity="secondary" :label="t('apps.empty.copy')" data-testid="app-list-copy" @click="copyAsk">
        <template #icon><Copy :size="14" /></template>
      </VButton>
    </div>
    <ul v-else-if="apps" class="rows">
      <li v-for="app in apps" :key="app.app_ref">
        <VRowButton :data-app="app.name" data-testid="app-list-item" @click="openApp(app.name)">
          <template #leading><Layers :size="13" class="glyph" /></template>
          <span class="name">{{ app.title ?? app.name }}</span>
          <template #trailing>
            <span class="key">{{ app.name }}</span>
            <VTag :value="scopeLabel(app.scope)" severity="secondary" rounded />
            <VButton v-if="app.scope !== 'default'" v-tooltip="t('apps.remove')" size="small" severity="danger" text :aria-label="t('apps.remove')" :disabled="deleting.busy.value" data-testid="app-list-delete" @click.stop="remove(app)">
              <template #icon><Trash2 :size="13" /></template>
            </VButton>
          </template>
        </VRowButton>
        <p v-if="app.error" class="error">{{ hostText(app.error) }}</p>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.list {
  display: flex;
  flex-direction: column;
  width: 100%;
  height: 100%;
  min-height: 0;
  overflow: auto;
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
  flex: 1;
  font-weight: 600;
}

.pad {
  margin: var(--vr-space-3);
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--vr-space-2);
  margin: auto;
  padding: var(--vr-space-5);
  text-align: center;
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
}

.ask {
  margin: 0;
  padding: var(--vr-space-2) var(--vr-space-3);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  white-space: pre-wrap;
  text-align: left;
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-md);
}

.rows {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  margin: 0;
  padding: var(--vr-space-2);
  list-style: none;
}

.name {
  display: block;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.key {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.error {
  margin: 0 var(--vr-space-2) var(--vr-space-1) var(--vr-space-6);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-danger);
}
</style>
