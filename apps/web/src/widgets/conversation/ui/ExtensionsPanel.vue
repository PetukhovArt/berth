<script setup lang="ts">
import { computed, nextTick, onUnmounted, shallowRef, useId, useTemplateRef } from 'vue';
import { Check, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VDialog, VMessage, VTag, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { acpGetExtensions, acpReload, acpSetExtension, describeError, type AcpExtension, type AcpExtensionKind } from '../../../entities/session';

const props = defineProps<{ agentId: string }>();
const emit = defineEmits<{ refreshed: [] }>();

const { t } = useI18n();
const visible = shallowRef(false);
const filterKind = shallowRef<AcpExtensionKind>('skill');
const loading = shallowRef(false);
const reloading = shallowRef(false);
const reloaded = shallowRef(false);
const busyId = shallowRef<string | null>(null);
const error = shallowRef<string | null>(null);
const items = shallowRef<AcpExtension[]>([]);
let reloadedTimer: ReturnType<typeof setTimeout> | null = null;

function clearReloaded() {
  if (reloadedTimer) {
    clearTimeout(reloadedTimer);
    reloadedTimer = null;
  }
  reloaded.value = false;
}

onUnmounted(clearReloaded);

const shown = computed(() => items.value.filter((item) => item.kind === filterKind.value));

const skills = computed(() => filterKind.value === 'skill');
const groups = computed(() => skills.value
  ? [
      { key: 'enabled', title: t('chat.extensions.enabledGroup'), rows: shown.value.filter(item => item.enabled) },
      { key: 'disabled', title: t('chat.extensions.disabledGroup'), rows: shown.value.filter(item => !item.enabled) },
    ]
  : [{ key: 'plugins', title: '', rows: shown.value }]);
const prefix = useId();
const phone = useIsPhone();
const list = useTemplateRef<HTMLElement>('list');
const current = shallowRef('enabled');

function trackGroup() {
  const box = list.value;
  const last = document.getElementById(prefix + 'disabled');
  if (!skills.value || !box || !last) return;
  const atEnd = box.scrollTop > 0 && box.scrollHeight - box.clientHeight - box.scrollTop <= 1;
  current.value = atEnd || last.getBoundingClientRect().top <= box.getBoundingClientRect().top + 1 ? 'disabled' : 'enabled';
}
const announcement = shallowRef('');

function jump(key: string) {
  const heading = document.getElementById(prefix + key);
  heading?.focus({ preventScroll: true });
  heading?.scrollIntoView({ block: 'start' });
  current.value = key;
}

async function load() {
  loading.value = true;
  error.value = null;
  try {
    items.value = await acpGetExtensions(props.agentId);
  } catch (e) {
    error.value = describeError(e);
  } finally {
    loading.value = false;
  }
}

async function open(kind: AcpExtensionKind) {
  filterKind.value = kind;
  current.value = 'enabled';
  announcement.value = '';
  items.value = [];
  error.value = null;
  clearReloaded();
  visible.value = true;
  await load();
}

async function toggle(item: AcpExtension, event: MouseEvent) {
  if (!item.writable || loading.value || busyId.value) return;
  const trigger = event.currentTarget as HTMLButtonElement;
  const section = skills.value ? trigger.closest('section') : null;
  const buttons = Array.from(section?.querySelectorAll<HTMLButtonElement>('button:not(:disabled)') ?? []);
  const index = buttons.indexOf(trigger);
  const neighbor = buttons[index + 1] ?? buttons[index - 1] ?? section?.querySelector('h3');
  busyId.value = item.id;
  error.value = null;
  try {
    await acpSetExtension(props.agentId, item.id, item.kind, !item.enabled);
    await load();
    if (skills.value && !error.value && shown.value.some(row => row.id === item.id && row.enabled !== item.enabled)) {
      announcement.value = t(item.enabled ? 'chat.extensions.didDisable' : 'chat.extensions.didEnable', { name: item.name });
    }
    emit('refreshed');
  } catch (e) {
    error.value = describeError(e);
  } finally {
    busyId.value = null;
    await nextTick();
    if (section && visible.value && (document.activeElement === document.body || document.activeElement === trigger)) {
      (trigger.isConnected ? trigger : neighbor)?.focus();
    }
  }
}

async function reload() {
  if (loading.value || reloading.value || busyId.value) return;
  reloading.value = true;
  clearReloaded();
  error.value = null;
  try {
    await acpReload(props.agentId);
    await load();
    emit('refreshed');
    if (!error.value) {
      reloaded.value = true;
      reloadedTimer = setTimeout(() => {
        reloaded.value = false;
        reloadedTimer = null;
      }, 2500);
    }
  } catch (e) {
    error.value = describeError(e);
  } finally {
    reloading.value = false;
  }
}

function scopeLabel(scope: AcpExtension['scope']): string {
  switch (scope) {
    case 'project':
      return t('chat.extensions.scope.project');
    case 'user':
      return t('chat.extensions.scope.user');
    case 'shared_setup':
      return t('chat.extensions.scope.sharedSetup');
    case 'plugin':
      return t('chat.extensions.scope.plugin');
  }
}

defineExpose({ open });
</script>

<template>
  <VDialog v-model:visible="visible" modal :pt="skills ? { header: { class: 'skills-catalog-header' }, headerActions: { style: { alignSelf: 'flex-start' } } } : undefined" :aria-label="t(skills ? 'chat.extensions.skillsTitle' : 'chat.extensions.pluginsTitle')" :style="{ width: skills ? 'min(900px, calc(100vw - 24px))' : 'min(560px, 92vw)' }" data-testid="chat-extensions-dialog">
    <template #header>
      <div class="dialog-head" :class="{ 'skills-toolbar': skills }">
        <div class="heading">
          <span class="dialog-title">
            {{ t(filterKind === 'plugin' ? 'chat.extensions.pluginsTitle' : 'chat.extensions.skillsTitle') }}
          </span>
          <VTag v-if="shown.length" :value="String(shown.length)" severity="secondary" />
        </div>
        <nav v-if="skills && shown.length" class="jumps" :aria-label="t('chat.extensions.sections')">
          <VButton v-for="group in groups" :key="group.key" size="small" outlined severity="secondary" :aria-current="current === group.key ? 'location' : undefined" :aria-controls="prefix + group.key" :label="group.title + ' · ' + group.rows.length" @click="jump(group.key)" />
        </nav>
        <VButton
          :aria-label="t(reloaded ? 'chat.extensions.reloaded' : 'chat.extensions.reload')"
          v-tooltip="skills && phone ? t(reloaded ? 'chat.extensions.reloaded' : 'chat.extensions.reload') : undefined"
          :label="skills && phone ? undefined : t(reloaded ? 'chat.extensions.reloaded' : 'chat.extensions.reload')"
          :severity="reloaded ? 'success' : 'secondary'"
          size="small"
          :loading="reloading"
          :disabled="loading || reloading || !!busyId"
          class="reload-btn"
          data-testid="chat-extensions-reload"
          @click="reload"
        >
          <template #icon>
            <Check v-if="reloaded" :size="13" />
            <RefreshCw v-else :size="13" />
          </template>
        </VButton>
      </div>
    </template>
    <div class="panel" :class="{ skills }">
      <span v-if="skills" class="sr-only" role="status">{{ announcement }}</span>
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <div v-if="loading && !shown.length" class="empty" data-testid="chat-extensions-loading">
        {{ t('common.loading') }}
      </div>
      <div v-else-if="!loading && !error && !shown.length" class="empty" data-testid="chat-extensions-empty">
        {{ t(filterKind === 'plugin' ? 'chat.extensions.emptyPlugins' : 'chat.extensions.emptySkills') }}
      </div>
      <template v-else-if="shown.length">
        <div ref="list" class="list" data-testid="chat-extensions-list" @scroll.passive="trackGroup">
          <section v-for="group in groups" :key="group.key" class="group" :aria-labelledby="skills ? prefix + group.key : undefined">
            <h3 v-if="skills" :id="prefix + group.key" tabindex="-1">{{ group.title }} <VTag :value="String(group.rows.length)" severity="secondary" /></h3>
            <p v-if="!group.rows.length" class="empty">{{ t(group.key === 'enabled' ? 'chat.extensions.noneEnabled' : 'chat.extensions.noneDisabled') }}</p>
            <div v-for="item in group.rows" :key="item.id" class="row" :data-testid="`chat-extension-${item.name}`" :data-unavailable="item.unavailable_reason ? 'true' : 'false'">
              <div class="info">
                <div class="head">
                  <span class="name">{{ item.name }}</span>
                  <VTag :value="scopeLabel(item.scope)" severity="secondary" />
                  <VTag v-if="item.unavailable_reason" :value="t('chat.extensions.unavailable')" severity="warn" />
                  <VTag v-else-if="!item.writable" :value="t('chat.extensions.readOnly')" severity="secondary" />
                </div>
                <p v-if="item.description" class="desc">{{ item.description }}</p>
                <p v-if="item.unavailable_reason" class="conflict" role="alert" data-testid="chat-extension-conflict">
                  {{ item.unavailable_reason }}
                </p>
              </div>
              <VButton
                v-if="item.writable"
                :label="t(item.enabled ? 'chat.extensions.disable' : 'chat.extensions.enable')"
                severity="secondary"
                size="small"
                :aria-label="t(item.enabled ? 'chat.extensions.disable' : 'chat.extensions.enable') + ' ' + item.name"
                :disabled="busyId === item.id || !!item.unavailable_reason"
                :data-testid="`chat-extension-toggle-${item.name}`"
                @click="toggle(item, $event)"
              />
            </div>
          </section>
        </div>
      </template>
    </div>
  </VDialog>
</template>

<style scoped>
.dialog-head {
  display: flex;
  flex: 1;
  gap: var(--vr-space-2);
  align-items: center;
  min-width: 0;
  padding-right: var(--vr-space-2);
}

.heading {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
}

:global(.skills-catalog-header) {
  align-items: flex-start;
  border-bottom: 1px solid var(--vr-color-border);
}

.skills-toolbar {
  flex-wrap: wrap;
  column-gap: var(--vr-space-4);
  min-height: 2em;
}

.skills-toolbar .dialog-title {
  font-size: var(--vr-font-size-lg);
}

.skills-toolbar .jumps button {
  box-shadow: inset 0 0 0 1px var(--vr-color-border);
}

.skills-toolbar .jumps button[aria-current] {
  background: var(--vr-color-surface-sunken);
  color: var(--vr-color-text);
  border-color: var(--vr-color-text-muted);
}

:root[data-vr-viewport='phone'] .skills-toolbar {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  column-gap: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .skills-toolbar .jumps {
  grid-column: 1 / -1;
  grid-row: 2;
}

:root[data-vr-viewport='phone'] .skills-toolbar .reload-btn {
  grid-column: 2;
  grid-row: 1;
}

.dialog-title {
  font-size: var(--vr-font-size-md);
  font-weight: 600;
  color: var(--vr-color-text);
}

.reload-btn {
  margin-left: auto;
}

.panel {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.list {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  max-height: min(420px, 60vh);
  overflow-y: auto;
}

.group {
  display: grid;
  gap: var(--vr-space-2);
}

.skills .list {
  max-height: min(680px, 65dvh);
  overscroll-behavior: contain;
}

:root[data-vr-viewport='phone'] .skills {
  height: 100%;
}

:root[data-vr-viewport='phone'] .skills .list {
  flex: 1;
  min-height: 0;
  max-height: none;
}

.jumps, .group h3 {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.group h3 {
  margin: 0;
  padding: var(--vr-space-2) 0;
  font-size: var(--vr-font-size-sm);
}

.skills .row {
  overflow-wrap: anywhere;
}

.skills .row > button {
  flex-shrink: 0;
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}

:root[data-vr-viewport='phone'] .skills .row {
  flex-direction: column;
}

.row {
  display: flex;
  gap: var(--vr-space-3);
  align-items: flex-start;
  justify-content: space-between;
  padding: var(--vr-space-2) var(--vr-space-3);
  background: var(--vr-color-surface-sunken);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.info {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.head {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
  align-items: center;
}

.name {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  color: var(--vr-color-text);
}

.desc {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.conflict {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-status-feedback);
}

.empty {
  padding: var(--vr-space-4);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
  text-align: center;
}
</style>
