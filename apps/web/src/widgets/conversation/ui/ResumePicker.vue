<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { VButton, VDialog, VInputText, VMessage, VRowButton, VRowList, VSelect, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronRight, Copy } from '../../../shared/ui/icons';
import { AGENT_KIND_LABEL, describeError, listProjectConversations, modelLabel, resumeConversation, useBerth, useExternalSessions, useSessionDock, type OrphanedSession } from '../../../entities/session';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { isDesktop } from '../../../bridge';
import { getClaudeProfileStatus, isClaudeProfile, profileMatchesOrigin, refreshClaudeProfile, useClaudeProjectOrigin, useProviders } from '../../../shared/api/providers';
import { useAiAccounts } from '../../../shared/api/connectors/ai';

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
const copyRow = shallowRef<ResumeRow | null>(null);
const targetProfile = shallowRef<string | null>(null);
const providers = useProviders();
const ai = useAiAccounts();
const projectOrigin = useClaudeProjectOrigin(computed(() => {
  const entities = berth?.entities.value;
  const target = props.worktreeId && entities?.worktrees.get(props.worktreeId);
  return target ? entities?.projects.get(target.project_id)?.repo_path ?? null : null;
}));
const personal = computed(() => ai.accounts.value.find((account) => account.kind === 'claude'));
const profiles = computed(() => providers.value.filter(({ id, enabled }) => enabled && (id === 'claude' || isClaudeProfile(id))));
const profileLabel = (id: string) => id === 'claude' ? t('settings.claudeAccounts.personal') : profiles.value.find((entry) => entry.id === id)?.name ?? t('chat.resume.unknownProfile');
const originProfile = (item: ResumeRow) => item.claudeProfile ?? 'claude';
const copyOptions = computed(() => {
  const row = copyRow.value;
  if (!row) return [];
  const origin = originProfile(row);
  return profiles.value.filter((profile) => profile.id !== origin && profileMatchesOrigin(profile, projectOrigin.value)).map(({ id }) => {
    const status = getClaudeProfileStatus(id);
    return {
      value: id,
      label: profileLabel(id),
      disabled: id === 'claude' ? personal.value?.status !== 'signed_in' : !status?.gateway_configured && !status?.signed_in,
    };
  });
});
const canCopy = (item: ResumeRow) => isDesktop && item.kind === 'claude' && profiles.value.some((profile) => profile.id !== originProfile(item) && profileMatchesOrigin(profile, projectOrigin.value));

watch(visible, (open) => {
  if (!open) {
    copyRow.value = null;
    targetProfile.value = null;
  }
});
const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return items.value;
  return items.value.filter((item) => [displayName(item), AGENT_KIND_LABEL[item.kind], item.branch, item.model && modelLabel(item.model)].some((value) => value?.toLowerCase().includes(q)));
});

function displayName(item: ResumeRow) {
  return item.title || t('chat.resume.noTitle', { id: item.sessionId.slice(0, 8) });
}

function details(item: ResumeRow) {
  return [AGENT_KIND_LABEL[item.kind], item.kind === 'claude' && profiles.value.length > 1 ? profileLabel(originProfile(item)) : '', item.model && modelLabel(item.model), item.branch, item.updatedAt ? formatRelative(item.updatedAt) : ''].filter(Boolean).join(' · ');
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

function beginCopy(item: ResumeRow) {
  if (!canCopy(item) || busyId.value) return;
  error.value = null;
  targetProfile.value = null;
  copyRow.value = item;
  void ai.refresh().catch(() => undefined);
  void Promise.allSettled(profiles.value.filter(({ id }) => isClaudeProfile(id)).map(({ id }) => refreshClaudeProfile(id)));
}

function cancelCopy() {
  copyRow.value = null;
  targetProfile.value = null;
  error.value = null;
}

function confirmCopy() {
  const item = copyRow.value;
  const target = targetProfile.value;
  if (item && target && copyOptions.value.some((option) => option.value === target && !option.disabled)) {
    void pick(item, target);
  }
}

async function pick(item: ResumeRow, copyToProfile?: string) {
  if (!props.worktreeId || busyId.value) return;
  if (item.openAgent && !copyToProfile) {
    dock.openWhenListed({ Agent: item.openAgent });
    visible.value = false;
    return;
  }
  busyId.value = item.key;
  error.value = null;
  try {
    const agentId = await resumeConversation({ harness: item.kind, id: item.sessionId, title: item.title }, props.worktreeId, copyToProfile);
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
    <div v-if="copyRow" class="panel" data-testid="chat-resume-copy">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <span class="name">{{ displayName(copyRow) }}</span>
      <p class="copy-notice">{{ t('chat.resume.copyNotice', { source: profileLabel(originProfile(copyRow)) }) }}</p>
      <VSelect v-model="targetProfile" :options="copyOptions" option-label="label" option-value="value" option-disabled="disabled" :placeholder="t('chat.resume.copyChoose')" :aria-label="t('chat.resume.copyChoose')" data-testid="chat-resume-copy-profile" />
      <div class="copy-actions">
        <VButton size="small" severity="secondary" :label="t('common.cancel')" :disabled="busyId !== null" @click="cancelCopy" />
        <VButton size="small" :label="t('chat.resume.copyConfirm')" :disabled="busyId !== null || !targetProfile" data-testid="chat-resume-copy-confirm" @click="confirmCopy" />
      </div>
    </div>
    <VRowList v-else class="panel">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <VInputText v-if="items.length" v-model="query" class="vr-outline-field" type="search" autofocus :aria-label="t('common.kit.filterPlaceholder')" :placeholder="t('common.kit.filterPlaceholder')" data-testid="chat-resume-filter" />
      <div v-if="loading && !items.length" class="empty" data-testid="chat-resume-loading">
        {{ t('common.loading') }}
      </div>
      <div v-else-if="!loading && !error && !filtered.length" class="empty" data-testid="chat-resume-empty">
        {{ items.length ? t('common.noResults') : t('chat.resume.empty') }}
      </div>
      <div v-else-if="filtered.length" class="list" data-testid="chat-resume-list">
        <div v-for="item in filtered" :key="item.key" class="entry" :data-session-id="item.sessionId">
          <VRowButton class="row" :disabled="busyId !== null" :aria-busy="busyId === item.key || undefined" data-testid="chat-resume-item" @click="pick(item)">
            <span class="info">
              <span v-tooltip="displayName(item)" class="name">{{ displayName(item) }}</span>
              <span v-tooltip="details(item)" class="meta"><HarnessIcon :harness="item.kind" :size="14" aria-hidden="true" /> {{ details(item) }}</span>
            </span>
            <template #trailing><ChevronRight class="chevron" :size="14" aria-hidden="true" /></template>
          </VRowButton>
          <VButton v-if="canCopy(item)" v-tooltip="t('chat.resume.copyAction')" size="small" severity="secondary" text :disabled="busyId !== null" :aria-label="t('chat.resume.copyAction')" data-testid="chat-resume-copy-action" @click="beginCopy(item)">
            <Copy :size="14" aria-hidden="true" />
          </VButton>
        </div>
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

.entry {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
}

.copy-notice {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-sm);
}

.copy-actions {
  display: flex;
  justify-content: flex-end;
  gap: var(--vr-space-2);
}

.row {
  flex: 1;
  min-width: 0;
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
