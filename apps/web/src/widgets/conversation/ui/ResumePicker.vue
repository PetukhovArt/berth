<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { VButton, VDialog, VInputText, VMessage, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { describeError, listProjectConversations, resumeConversation, useBerth, useSessionDock, type OrphanedSession } from '../../../entities/session';

const props = defineProps<{ worktreeId: string | null }>();

const { t, formatRelative } = useI18n();
const berth = useBerth();
const dock = useSessionDock();
const visible = shallowRef(false);
const loading = shallowRef(false);
const busyId = shallowRef<string | null>(null);
const error = shallowRef<string | null>(null);
const items = shallowRef<OrphanedSession[]>([]);
const query = shallowRef('');
const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return items.value;
  return items.value.filter((item) => item.name.toLowerCase().includes(q) || item.kind.toLowerCase().includes(q));
});

async function open() {
  visible.value = true;
  error.value = null;
  items.value = [];
  query.value = '';
  if (!props.worktreeId || !berth) return;
  const worktree = berth.entities.value.worktrees.get(props.worktreeId);
  if (!worktree) return;
  loading.value = true;
  try {
    items.value = await listProjectConversations(worktree.project_id);
  } catch (e) {
    error.value = describeError(e);
  } finally {
    loading.value = false;
  }
}

async function pick(item: OrphanedSession) {
  if (!props.worktreeId || busyId.value) return;
  busyId.value = item.session_id;
  error.value = null;
  try {
    const agentId = await resumeConversation({ harness: item.kind, id: item.session_id, title: item.name }, props.worktreeId);
    visible.value = false;
    dock.openWhenListed({ Agent: agentId });
  } catch (e) {
    error.value = describeError(e);
  } finally {
    busyId.value = null;
  }
}

defineExpose({ open });
</script>

<template>
  <VDialog v-model:visible="visible" modal :header="t('chat.resume.title')" :style="{ width: 'min(520px, 92vw)' }" data-testid="chat-resume-dialog">
    <div class="panel">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <VInputText v-if="items.length >= 8" v-model="query" size="small" :placeholder="t('common.kit.filterPlaceholder')" data-testid="chat-resume-filter" />
      <div v-if="loading && !items.length" class="empty" data-testid="chat-resume-loading">
        {{ t('common.loading') }}
      </div>
      <div v-else-if="!loading && !error && !filtered.length" class="empty" data-testid="chat-resume-empty">
        {{ items.length ? t('common.noResults') : t('chat.resume.empty') }}
      </div>
      <div v-else-if="filtered.length" class="list" data-testid="chat-resume-list">
        <div v-for="item in filtered" :key="item.session_id" class="row" data-testid="chat-resume-item">
          <div class="info">
            <span v-tooltip="item.name" class="name">{{ item.name }}</span>
            <span class="meta">{{ item.kind }} · {{ formatRelative(item.orphaned_at ?? item.created_at) }}</span>
          </div>
          <VButton :label="t('chat.resume.pick')" severity="secondary" size="small" :disabled="busyId === item.session_id" @click="pick(item)" />
        </div>
      </div>
    </div>
  </VDialog>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.list {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  max-height: min(400px, 60vh);
  overflow-y: auto;
}

.row {
  display: flex;
  gap: var(--vr-space-3);
  align-items: center;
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

.name {
  overflow: hidden;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  color: var(--vr-color-text);
  text-overflow: ellipsis;
  white-space: nowrap;
}

.meta {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.empty {
  padding: var(--vr-space-4);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
  text-align: center;
}
</style>
