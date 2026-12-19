<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef, watch } from 'vue';
import { VButton, VDialog, VInputText, VMessage, VRowButton, VRowList, VSelect, vTooltip } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ChevronRight } from '../../../shared/ui/icons';
import { AGENT_KIND_LABEL, acknowledged, addPromptQuote, createAcpAgent, describeError, externalKey, isHarness, listProjectConversations, modelLabel, resumeConversation, useBerth, useExternalSessions, useSessionDock, type AgentKind, type OrphanedSession } from '../../../entities/session';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { isDesktop } from '../../../bridge';
import { getClaudeProfileStatus, getSubscriptionProfileStatus, isClaudeProfile, isNamedProfile, isOfferedProvider, profileFamily, profileMatchesOrigin, refreshClaudeProfile, refreshSubscriptionProfile, useClaudeProjectOrigin, useProviders } from '../../../shared/api/providers';
import { useAiAccounts, type AiKind } from '../../../shared/api/connectors/ai';

import { projectResumeRows, type ResumeRow } from '../model/resumeRows';
import { readResumeContext } from '../model/resumeContext';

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
const worktree = computed(() => {
  const entities = berth?.entities.value;
  return props.worktreeId ? entities?.worktrees.get(props.worktreeId) ?? null : null;
});
const items = computed(() => {
  const entities = berth?.entities.value;
  if (!entities || !worktree.value) return [];
  return projectResumeRows(worktree.value.project_id, entities, orphans.value, external?.anyByKey.value.values() ?? []);
});
const query = shallowRef('');
const selected = shallowRef<ResumeRow | null>(null);
const routePanel = useTemplateRef<HTMLElement>('routePanel');
const resumeList = useTemplateRef<{ $el: HTMLElement }>('resumeList');
const authChecks = shallowRef(new Map<string, symbol | 'done'>());
const targetAgent = shallowRef<AgentKind | null>(null);
const targetProfile = shallowRef<string | null>(null);
const providers = useProviders();
const ai = useAiAccounts();
const projectOrigin = useClaudeProjectOrigin(computed(() => {
  const projectId = worktree.value?.project_id;
  return projectId ? berth?.entities.value.projects.get(projectId)?.repo_path ?? null : null;
}));
const ACCOUNT_OF: Readonly<Partial<Record<AgentKind, AiKind>>> = { claude: 'claude', codex: 'codex', grok: 'grok_build', antigravity: 'antigravity' };
const originProfile = (item: ResumeRow) => item.provider ?? item.kind;
const profileLabel = (id: string, family: AgentKind) => {
  if (id === family) return t('settings.claudeAccounts.personal');
  const profile = providers.value.find((entry) => entry.id === id);
  const label = profile?.name ?? t('chat.resume.unknownProfile');
  return profile?.archived ? t('chat.resume.archivedProfile', { name: label }) : label;
};
const enabledProviders = computed(() => providers.value.filter((provider) =>
  isDesktop && !selected.value?.workItem && provider.enabled && !provider.archived && provider.acp
    && isOfferedProvider(provider) && profileMatchesOrigin(provider, projectOrigin.value)));
const agentOptions = computed(() => {
  const row = selected.value;
  if (!row) return [];
  const families = new Set([row.kind]);
  for (const { id } of enabledProviders.value) {
    const family = profileFamily(id) ?? id;
    if (isHarness(family)) families.add(family);
  }
  return [...families].map((value) => ({ value, label: AGENT_KIND_LABEL[value] }));
});
const profileOptions = computed(() => {
  const row = selected.value;
  const family = targetAgent.value;
  if (!row || !family) return [];
  const original = originProfile(row);
  const options = new Map<string, { value: string; label: string; disabled: boolean }>();
  if (row.kind === family) {
    options.set(original, { value: original, label: profileLabel(original, family), disabled: false });
  }
  const accountKind = ACCOUNT_OF[family];
  const baseStatus = ai.accounts.value.find((account) => account.kind === accountKind)?.status;
  for (const { id, found } of enabledProviders.value) {
    if ((profileFamily(id) ?? id) !== family || options.has(id)) continue;
    const claude = isClaudeProfile(id) ? getClaudeProfileStatus(id) : undefined;
    const named = claude ?? getSubscriptionProfileStatus(id);
    const check = authChecks.value.get(id);
    let reason = '';
    if (found === false || (id === family && baseStatus === 'not_installed')) {
      reason = t('agents.newSession.kindMissing');
    } else if (typeof check === 'symbol' || (id === family && accountKind && ai.pending.value[accountKind])) {
      reason = t('agents.newSession.kindChecking');
    } else if (id === family ? baseStatus === 'signed_in' : named?.signed_in || claude?.gateway_configured) {
    } else if (claude?.gateway && !claude.gateway_configured) {
      reason = t('chat.resume.serverNotConfigured');
    } else if (id === family ? baseStatus === 'signed_out' : named) {
      reason = t('agents.newSession.kindSignedOut');
    } else {
      reason = t('agents.newSession.kindUnverified');
    }
    const label = profileLabel(id, family);
    options.set(id, { value: id, label: reason ? t('chat.resume.unavailableProfile', { name: label, reason }) : label, disabled: !!reason });
  }
  return [...options.values()];
});

type Route = 'original' | 'claudeCopy' | 'codexSwitch' | 'context';
const route = computed<Route>(() => {
  const row = selected.value;
  if (!row || (targetAgent.value === row.kind && targetProfile.value === originProfile(row))) return 'original';
  if (targetAgent.value === 'claude' && row.kind === 'claude' &&
      (originProfile(row) === 'claude' || isClaudeProfile(originProfile(row)))) return 'claudeCopy';
  if (targetAgent.value === 'codex' && row.canSwitchCodex) return 'codexSwitch';
  return 'context';
});
const selectedProfile = computed(() => profileOptions.value.find(({ value }) => value === targetProfile.value));
watch([targetAgent, enabledProviders], ([family, choices]) => {
  const row = selected.value;
  if (!row || !family) return;
  for (const { id, found } of choices) {
    if (found === false || (profileFamily(id) ?? id) !== family ||
        (family === row.kind && id === originProfile(row)) || authChecks.value.has(id)) continue;
    const kind = ACCOUNT_OF[family];
    if (id === family && (!kind || ai.accounts.value.find(({ kind: value }) => value === kind)?.status === 'signed_in')) continue;
    if (id !== family && (isClaudeProfile(id) ? getClaudeProfileStatus(id) : getSubscriptionProfileStatus(id))) continue;
    const request = Symbol();
    authChecks.value = new Map(authChecks.value).set(id, request);
    const task = id === family && kind ? ai.recheck(kind)
      : isClaudeProfile(id) ? refreshClaudeProfile(id) : refreshSubscriptionProfile(id);
    void task.catch(() => undefined).finally(() => {
      if (authChecks.value.get(id) === request) authChecks.value = new Map(authChecks.value).set(id, 'done');
    });
  }
}, { flush: 'post' });

watch(profileOptions, (options) => {
  if (targetProfile.value !== null) return;
  const first = options.find(({ disabled }) => !disabled);
  if (first) targetProfile.value = first.value;
});
const canContinue = computed(() => !!targetAgent.value && profileOptions.value.some((option) => option.value === targetProfile.value && !option.disabled));
const actionLabel = computed(() => {
  if (route.value === 'claudeCopy') return t('chat.resume.continueCopy');
  if (route.value === 'codexSwitch') return t('chat.resume.switchAccount');
  if (route.value === 'context') return t('chat.resume.startNewChat');
  return t('chat.resume.pick');
});
const routeNotice = computed(() => {
  const row = selected.value;
  if (!row) return '';
  if (!canContinue.value) return selectedProfile.value?.label ?? t('chat.resume.noAvailableProfile');
  if (route.value === 'claudeCopy') return t('chat.resume.copyNotice', { source: profileLabel(originProfile(row), row.kind) });
  if (route.value === 'codexSwitch') return t('settings.codexAccounts.switchHint');
  if (route.value === 'context') return t('chat.resume.contextNotice');
  return t('chat.resume.originalNotice');
});

watch(visible, (open) => {
  if (!open) {
    selected.value = null;
    targetAgent.value = null;
    targetProfile.value = null;
  }
});
const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  if (!q) return items.value;
  return items.value.filter((item) => [displayName(item), AGENT_KIND_LABEL[item.kind], item.branch, item.model && modelLabel(item.model), nativeAntigravityTitle(item), item.kind === 'antigravity' ? item.sessionId : ''].some((value) => value?.toLowerCase().includes(q)));
});

function displayName(item: ResumeRow) {
  return item.title || t('chat.resume.noTitle', { id: item.sessionId.slice(0, 8) });
}

function nativeAntigravityTitle(item: ResumeRow) {
  if (originProfile(item) !== 'antigravity') return undefined;
  const nativeTitle = external?.anyByKey.value.get(externalKey({ harness: 'antigravity', id: item.sessionId }))?.title;
  return nativeTitle !== item.title ? nativeTitle : undefined;
}

function details(item: ResumeRow) {
  const provider = originProfile(item);
  return [AGENT_KIND_LABEL[item.kind], nativeAntigravityTitle(item), item.kind === 'antigravity' ? item.sessionId.slice(0, 8) : '', provider !== item.kind ? profileLabel(provider, item.kind) : '', item.model && modelLabel(item.model), item.branch, item.updatedAt ? formatRelative(item.updatedAt) : ''].filter(Boolean).join(' · ');
}

async function open() {
  visible.value = true;
  error.value = null;
  orphans.value = [];
  query.value = '';
  authChecks.value = new Map();
  if (isDesktop) void ai.load();
  const current = worktree.value;
  if (!current) return;
  loading.value = true;
  try {
    orphans.value = await listProjectConversations(current.project_id);
  } catch (e) {
    error.value = describeError(e);
  } finally {
    loading.value = false;
  }
}

function choose(item: ResumeRow) {
  if (busyId.value) return;
  error.value = null;
  selected.value = item;
  targetAgent.value = item.kind;
  targetProfile.value = originProfile(item);
  void nextTick(() => routePanel.value?.querySelector<HTMLElement>('[role="combobox"]')?.focus());
}

function chooseAgent(value: AgentKind) {
  targetAgent.value = value;
  const row = selected.value;
  targetProfile.value = row && value === row.kind
    ? originProfile(row)
    : profileOptions.value.find(({ disabled }) => !disabled)?.value ?? null;
}

function cancelChoice() {
  const key = selected.value?.key;
  selected.value = null;
  targetAgent.value = null;
  targetProfile.value = null;
  error.value = null;
  void nextTick(() => {
    const list = resumeList.value?.$el;
    const entry = [...(list?.querySelectorAll<HTMLElement>('[data-resume-key]') ?? [])].find(row => row.dataset.resumeKey === key);
    (entry?.querySelector<HTMLElement>('button') ?? list?.querySelector<HTMLElement>('input[type=search]'))?.focus();
  });
}

async function pick() {
  const item = selected.value;
  const target = targetProfile.value;
  const current = worktree.value;
  if (!item || !target || !current || busyId.value || !canContinue.value) return;
  if (!items.value.some((row) => row.key === item.key && row.ownerAgent === item.ownerAgent)) return;
  const ownerWorktree = item.ownerWorktree ? berth?.entities.value.worktrees.get(item.ownerWorktree) : undefined;
  const destination = ownerWorktree?.project_id === current.project_id ? ownerWorktree.id : current.id;
  const operation = route.value;
  busyId.value = item.key;
  error.value = null;
  try {
    let agentId: string;
    const conversation = { harness: item.kind, id: item.sessionId, title: item.title };
    if (operation === 'original') {
      agentId = item.openAgent ?? await resumeConversation(conversation, current.id);
    } else if (operation === 'claudeCopy') {
      agentId = await resumeConversation(conversation, destination, target);
    } else if (operation === 'codexSwitch' && item.ownerAgent) {
      await acknowledged({ SwitchCodexProfile: { agent: item.ownerAgent, provider: target } });
      agentId = item.ownerAgent;
    } else {
      const context = await readResumeContext(item).catch(() => '');
      if (!context) throw Error(t('chat.resume.noContext'));
      const created = await createAcpAgent(destination, displayName(item).slice(0, 120), target, false);
      if (!created || !('Agent' in created)) throw Error(t('agents.errors.noAgentCreated'));
      agentId = created.Agent;
      addPromptQuote({ Agent: agentId }, { label: t('chat.resume.contextLabel'), text: context });
    }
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
  <VDialog v-model:visible="visible" modal :closable="busyId === null" :close-on-escape="busyId === null" :header="t('chat.resume.title')" :style="{ width: 'min(520px, 92vw)' }" data-testid="chat-resume-dialog">
    <div v-if="selected" ref="routePanel" class="panel" data-testid="chat-resume-route">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <span class="name">{{ displayName(selected) }}</span>
      <div class="route-fields">
        <label class="route-field">
          <span>{{ t('chat.resume.agent') }}</span>
          <VSelect :model-value="targetAgent" :options="agentOptions" option-label="label" option-value="value" :aria-label="t('chat.resume.agent')" :disabled="busyId !== null" data-testid="chat-resume-agent" @update:model-value="chooseAgent" />
        </label>
        <label class="route-field">
          <span>{{ t('chat.resume.profile') }}</span>
          <VSelect v-model="targetProfile" :options="profileOptions" option-label="label" option-value="value" option-disabled="disabled" :aria-label="t('chat.resume.profile')" :disabled="busyId !== null" data-testid="chat-resume-profile" />
        </label>
      </div>
      <p class="copy-notice">{{ routeNotice }}</p>
      <div class="copy-actions">
        <VButton size="small" severity="secondary" :label="t('common.back')" :disabled="busyId !== null" @click="cancelChoice" />
        <VButton size="small" :label="actionLabel" :disabled="busyId !== null || !canContinue" data-testid="chat-resume-confirm" @click="pick" />
      </div>
    </div>
    <VRowList v-else ref="resumeList" class="panel">
      <VMessage v-if="error" severity="error" :closable="false">{{ error }}</VMessage>
      <VInputText v-if="items.length" v-model="query" class="vr-outline-field" type="search" autofocus :aria-label="t('common.kit.filterPlaceholder')" :placeholder="t('common.kit.filterPlaceholder')" data-testid="chat-resume-filter" />
      <div v-if="loading && !items.length" class="empty" data-testid="chat-resume-loading">
        {{ t('common.loading') }}
      </div>
      <div v-else-if="!loading && !error && !filtered.length" class="empty" data-testid="chat-resume-empty">
        {{ items.length ? t('common.noResults') : t('chat.resume.empty') }}
      </div>
      <div v-else-if="filtered.length" class="list" data-testid="chat-resume-list">
        <div v-for="item in filtered" :key="item.key" class="entry" :data-session-id="item.sessionId" :data-resume-key="item.key">
          <VRowButton class="row" :disabled="busyId !== null" :aria-busy="busyId === item.key || undefined" data-testid="chat-resume-item" @click="choose(item)">
            <span class="info">
              <span v-tooltip="displayName(item)" class="name">{{ displayName(item) }}</span>
              <span v-tooltip="details(item)" class="meta"><HarnessIcon :harness="item.kind" :size="14" aria-hidden="true" /> {{ details(item) }}</span>
            </span>
            <template #trailing><ChevronRight class="chevron" :size="14" aria-hidden="true" /></template>
          </VRowButton>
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

.route-fields {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
  gap: var(--vr-space-2);
}

.route-field {
  display: grid;
  min-width: 0;
  gap: var(--vr-space-1);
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
