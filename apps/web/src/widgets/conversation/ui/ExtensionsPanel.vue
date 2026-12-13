<script setup lang="ts">
import { computed, onUnmounted, shallowRef } from 'vue';
import { Check, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VDialog, VMessage, VTag } from '../../../shared/ui/kit';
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
  items.value = [];
  error.value = null;
  clearReloaded();
  visible.value = true;
  await load();
}

async function toggle(item: AcpExtension) {
  if (!item.writable || loading.value || busyId.value) return;
  busyId.value = item.id;
  error.value = null;
  try {
    await acpSetExtension(props.agentId, item.id, item.kind, !item.enabled);
    await load();
    emit('refreshed');
  } catch (e) {
    error.value = describeError(e);
  } finally {
    busyId.value = null;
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
  <VDialog v-model:visible="visible" modal :style="{ width: 'min(560px, 92vw)' }" data-testid="chat-extensions-dialog">
    <template #header>
      <div class="dialog-head">
        <span class="dialog-title">
          {{ t(filterKind === 'plugin' ? 'chat.extensions.pluginsTitle' : 'chat.extensions.skillsTitle') }}
        </span>
        <VTag v-if="shown.length" :value="String(shown.length)" severity="secondary" />
        <VButton
          :label="t(reloaded ? 'chat.extensions.reloaded' : 'chat.extensions.reload')"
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
    <div class="panel">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <div v-if="loading && !shown.length" class="empty" data-testid="chat-extensions-loading">
        {{ t('common.loading') }}
      </div>
      <div v-else-if="!loading && !error && !shown.length" class="empty" data-testid="chat-extensions-empty">
        {{ t(filterKind === 'plugin' ? 'chat.extensions.emptyPlugins' : 'chat.extensions.emptySkills') }}
      </div>
      <div v-else-if="shown.length" class="list" data-testid="chat-extensions-list">
        <div v-for="item in shown" :key="item.id" class="row" :data-testid="`chat-extension-${item.name}`" :data-unavailable="item.unavailable_reason ? 'true' : 'false'">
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
            :disabled="busyId === item.id || !!item.unavailable_reason"
            :data-testid="`chat-extension-toggle-${item.name}`"
            @click="toggle(item)"
          />
        </div>
      </div>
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
