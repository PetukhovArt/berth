<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { Plug, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VMessage, VPopover, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { openUrl } from '../../../bridge';
import { describeError, type AcpMcpAction, type AcpMcpServer } from '../../../entities/session';

const props = defineProps<{ servers: readonly AcpMcpServer[]; manage: boolean; refresh: () => Promise<void>; control: (server: string, action: AcpMcpAction) => Promise<void> }>();

const { t } = useI18n();
const trigger = useTemplateRef<{ $el: HTMLElement }>('trigger');
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const refreshing = shallowRef(false);
const busy = shallowRef<string | null>(null);
const actionError = shallowRef<string | null>(null);

const activeServers = computed(() => props.servers.filter((server) => server.status !== null));
const configuredServers = computed(() => props.servers.filter((server) => server.status === null));

defineExpose({ open: () => trigger.value?.$el.click() });

const ACTIONS: Record<string, readonly AcpMcpAction[]> = {
  connected: ['disable'],
  failed: ['reconnect', 'disable'],
  pending: ['disable'],
  'needs-auth': ['authenticate', 'disable'],
  disabled: ['enable'],
};

function actionsOf(status: string | null): readonly AcpMcpAction[] {
  return props.manage && status ? (ACTIONS[status] ?? []) : [];
}

async function run(server: AcpMcpServer, action: AcpMcpAction) {
  busy.value = server.name;
  actionError.value = null;
  try {
    await props.control(server.name, action);
    const url = action === 'authenticate' ? props.servers.find((s) => s.name === server.name)?.auth_url : null;
    if (url) await openUrl(url);
  } catch (e) {
    actionError.value = describeError(e);
  } finally {
    busy.value = null;
  }
}

async function reload() {
  if (refreshing.value) return;
  refreshing.value = true;
  try {
    await props.refresh();
  } finally {
    refreshing.value = false;
  }
}

function onOpen() {
  void reload();
}

function label(status: string | null): string {
  switch (status) {
    case null:
      return t('chat.mcp.configured');
    case 'connected':
      return t('chat.mcp.connected');
    case 'failed':
      return t('chat.mcp.failed');
    case 'pending':
      return t('chat.mcp.pending');
    case 'needs-auth':
      return t('chat.mcp.needsAuth');
    case 'disabled':
      return t('chat.mcp.disabled');
    default:
      return status;
  }
}

function tone(status: string | null): string {
  if (status === 'connected') return 'ok';
  if (status === 'failed' || status === 'needs-auth') return 'bad';
  if (status === 'pending') return 'wait';
  return 'idle';
}
</script>

<template>
  <VButton ref="trigger" v-tooltip="t('chat.mcp.title')" class="picker" :label="String(servers.length)" text severity="secondary" size="small" aria-haspopup="dialog" data-testid="chat-mcp" @click="popover?.toggle($event)">
    <template #icon><Plug :size="12" /></template>
  </VButton>
  <VPopover ref="popover" @show="onOpen">
    <div class="list" role="dialog" :aria-label="t('chat.mcp.title')" data-testid="chat-mcp-list">
      <VMessage v-if="actionError" severity="error" :closable="false" data-testid="chat-mcp-error">{{ actionError }}</VMessage>
      <template v-if="activeServers.length">
        <div class="group-title" data-testid="chat-mcp-active-heading">{{ t('chat.mcp.activeGroup') }}</div>
        <div v-for="server in activeServers" :key="server.name" class="item" data-testid="chat-mcp-server" :data-status="server.status ?? 'configured'">
          <span class="dot" :data-tone="tone(server.status)" />
          <span class="name">{{ server.name }}</span>
          <span v-tooltip="server.error ?? undefined" class="state">{{ label(server.status) }}</span>
          <VButton v-for="action in actionsOf(server.status)" :key="action" class="act" :label="t(action === 'authenticate' ? 'chat.mcp.signIn' : `chat.mcp.${action}`)" severity="secondary" size="small" :disabled="busy === server.name" :data-testid="`chat-mcp-${action}`" @click="run(server, action)" />
        </div>
      </template>
      <template v-if="configuredServers.length">
        <div class="group-title" data-testid="chat-mcp-configured-heading">{{ t('chat.mcp.configuredGroup') }}</div>
        <div v-for="server in configuredServers" :key="server.name" class="item" data-testid="chat-mcp-server" data-status="configured">
          <span class="dot" data-tone="idle" />
          <span class="name">{{ server.name }}</span>
          <span class="state">{{ label(null) }}</span>
        </div>
      </template>
      <VButton class="refresh" :label="t('chat.mcp.refresh')" text severity="secondary" size="small" :disabled="refreshing" :aria-busy="refreshing" data-testid="chat-mcp-refresh" @click="reload">
        <template #icon><RefreshCw :size="13" /></template>
      </VButton>
    </div>
  </VPopover>
</template>

<style scoped>
.picker {
  flex: none;
  height: 26px;
  padding: 0 var(--vr-space-2);
  border-radius: var(--vr-radius-control);
}

.list {
  display: flex;
  flex-direction: column;
  min-width: 220px;
  max-height: min(320px, 45vh);
  overflow-y: auto;
}

.group-title {
  padding: var(--vr-space-1) var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
  text-transform: uppercase;
}

.item {
  display: flex;
  gap: var(--vr-space-2);
  align-items: center;
  min-height: var(--vr-size-row);
  padding: var(--vr-space-1) var(--vr-space-2);
  font-size: var(--vr-font-size-control);
  color: var(--vr-color-text);
}

.refresh {
  justify-content: flex-start;
}

.dot {
  flex: none;
  width: 8px;
  height: 8px;
  background: var(--vr-color-text-subtle);
  border-radius: 50%;
}

.dot[data-tone='ok'] {
  background: var(--vr-status-live);
}

.dot[data-tone='bad'] {
  background: var(--vr-status-crashed);
}

.dot[data-tone='wait'] {
  background: var(--vr-status-running);
}

.act {
  flex: none;
}

.name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.state {
  flex: none;
  color: var(--vr-color-text-muted);
}
</style>
