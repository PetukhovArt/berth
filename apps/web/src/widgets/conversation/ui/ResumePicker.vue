<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { VDialog, VInputText, VMessage, VRowButton, VRowList, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronRight } from '../../../shared/ui/icons';
import { AGENT_KIND_LABEL, describeError, listProjectConversations, modelLabel, resumeConversation, useBerth, useExternalSessions, useSessionDock, type OrphanedSession } from '../../../entities/session';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';

import { projectResumeRows, type ResumeRow } from '../model/resumeRows';

const props = defineProps<{ worktreeId: string | null }>();

const { t, formatRelative } = useI18n();
const berth = useBerth();
const dock = useSessionDock();
const external = useExternalSessions();
const visible = shallowRef(false);
const loading = shallowRef(false);
const busyId = shallowRef<string | null>(null);
const error = shallowRef<string | null>(null);
const orphans = shallowRef<OrphanedSession[]>([]);
const items = computed(() => {
  const entities = berth?.entities.value;
  const worktree = props.worktreeId && entities?.worktrees.get(props.worktreeId);
  if (!entities || !worktree) return [];
  return projectResumeRows(worktree.project_id, entities, orphans.value, external?.anyByKey.value.values() ?? []);
});
const query = shallowRef('');
const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return items.value;
  return items.value.filter((item) => [displayName(item), AGENT_KIND_LABEL[item.kind], item.branch, item.model && modelLabel(item.model)].some((value) => value?.toLowerCase().includes(q)));
});

function displayName(item: ResumeRow) {
  return item.title || t('chat.resume.noTitle', { id: item.sessionId.slice(0, 8) });
}

function details(item: ResumeRow) {
  return [AGENT_KIND_LABEL[item.kind], item.model && modelLabel(item.model), item.branch, item.updatedAt ? formatRelative(item.updatedAt) : ''].filter(Boolean).join(' · ');
}

async function open() {
  visible.value = true;
  error.value = null;
  orphans.value = [];
  query.value = '';
  if (!props.worktreeId || !berth) return;
  const worktree = berth.entities.value.worktrees.get(props.worktreeId);
  if (!worktree) return;
  loading.value = true;
  try {
    orphans.value = await listProjectConversations(worktree.project_id);
  } catch (e) {
    error.value = describeError(e);
  } finally {
    loading.value = false;
  }
}

async function pick(item: ResumeRow) {
  if (!props.worktreeId || busyId.value) return;
  if (item.openAgent) {
    dock.openWhenListed({ Agent: item.openAgent });
    visible.value = false;
    return;
  }
  busyId.value = item.key;
  error.value = null;
  try {
    const agentId = await resumeConversation({ harness: item.kind, id: item.sessionId, title: item.title }, props.worktreeId);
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
    <VRowList class="panel">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <VInputText v-if="items.length" v-model="query" class="vr-outline-field" type="search" autofocus :aria-label="t('common.kit.filterPlaceholder')" :placeholder="t('common.kit.filterPlaceholder')" data-testid="chat-resume-filter" />
      <div v-if="loading && !items.length" class="empty" data-testid="chat-resume-loading">
        {{ t('common.loading') }}
      </div>
      <div v-else-if="!loading && !error && !filtered.length" class="empty" data-testid="chat-resume-empty">
        {{ items.length ? t('common.noResults') : t('chat.resume.empty') }}
      </div>
      <div v-else-if="filtered.length" class="list" data-testid="chat-resume-list">
        <VRowButton v-for="item in filtered" :key="item.key" class="row" :disabled="busyId !== null" :aria-busy="busyId === item.key || undefined" data-testid="chat-resume-item" @click="pick(item)">
          <span class="info">
            <span v-tooltip="displayName(item)" class="name">{{ displayName(item) }}</span>
            <span v-tooltip="details(item)" class="meta"><HarnessIcon :harness="item.kind" :size="14" aria-hidden="true" /> {{ details(item) }}</span>
          </span>
          <template #trailing><ChevronRight class="chevron" :size="14" aria-hidden="true" /></template>
        </VRowButton>
      </div>
    </VRowList>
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
  flex: none;
  padding: var(--vr-space-2) var(--vr-space-3);
  background: var(--vr-color-surface-sunken);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.chevron {
  color: var(--vr-color-text-muted);
}

.info {
  display: flex;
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
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.meta :deep(.harness) {
  vertical-align: text-bottom;
}

.empty {
  padding: var(--vr-space-4);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
  text-align: center;
}
</style>
