<script setup lang="ts">
import { computed, onMounted, onUnmounted, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { pendingLeadsTo } from '../../../shared/lib/commands/dispatcher';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { numberLabel, knownMr, lookupMr } from '../../../entities/merge-request';
import { changesSummary, lookupChanges } from '../model/worktreeChanged';
import { t } from '../../../shared/lib/i18n/i18n';
import { isChat, useBerth } from '../../../entities/session';
import { VButton, VSelectButton, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import { ArrowLeft, FileDiff, GitPullRequest, MessageSquare, MessagesSquare, SquareTerminal } from '../../../shared/ui/icons';
import { homeView, isAvailable, sessionViewModes, showView, talkViewOf, viewOf, worktreeOf, type SessionView, type SessionViewMode } from '../model/sessionView';

const props = defineProps<{ panel: DockviewPanelApi; active: boolean; compact?: boolean; minimal?: boolean; history?: boolean }>();

const berth = useBerth();
const worktree = computed(() => worktreeOf(props.panel.id));
const current = computed(() => viewOf(props.panel.id));
const phone = useIsPhone();
const summary = computed(() => worktree.value ? changesSummary(worktree.value.path) : undefined);
const changesTitle = computed(() => summary.value
  ? `${t('agents.sessionView.diff')} · ${t('forge.diff.fileCount', { count: summary.value.files })} · +${summary.value.additions} −${summary.value.deletions}`
  : t('agents.sessionView.diff'));
const diffLabel = computed(() => props.history && current.value === 'diff' ? t('agents.sessionView.history') : changesTitle.value);
let refresh: number | undefined;
onMounted(() => {
  if (props.minimal) refresh = window.setInterval(() => {
    if (props.active && !document.hidden && worktree.value) lookupChanges(worktree.value.path);
  }, 5_000);
});
onUnmounted(() => window.clearInterval(refresh));
const backend = computed(() => {
  const ref = berth?.sessions.value.get(props.panel.id)?.ref;
  const agent = ref && 'Agent' in ref ? berth?.entities.value.agents.get(ref.Agent) : null;
  if (!agent) return null;
  return isChat(agent) ? 'chat' : 'terminal';
});

watch(backend, (next, previous) => {
  if (next && previous) showView(props.panel.id, next);
});

const modes = computed(() => {
  const available = sessionViewModes.filter((mode) => isAvailable(props.panel.id, mode.view));
  if (!phone.value) return available;
  const home = homeView(props.panel.id);
  const rank = (view: SessionView) => (view === home ? 2 : view === 'chat' ? 1 : 0);
  return [...available].sort((a, b) => rank(b.view) - rank(a.view));
});

watch(
  () => [worktree.value?.path, worktree.value?.branch, berth?.sessions.value.get(props.panel.id)?.status, props.active] as const,
  ([path, branch]) => {
    if (!path || !branch) return;
    void lookupMr(path, branch);
    lookupChanges(path);
  },
  { immediate: true },
);

function viewLabel(mode: SessionViewMode): string {
  if (mode.view === 'chat' && phone.value && backend.value === 'terminal') return t('agents.sessionView.terminal');
  return t(`agents.sessionView.${mode.view}`);
}

function label(mode: SessionViewMode): string {
  const name = viewLabel(mode);
  const shortcut = shortcutLabel(mode.action);
  return shortcut ? t('agents.sessionView.withShortcut', { name, shortcut }) : name;
}

function title(mode: SessionViewMode): string {
  const mr = mode.view === 'mr' && worktree.value ? knownMr(worktree.value.path, worktree.value.branch) : null;
  return mr ? `${label(mode)}\n${numberLabel(mr)} ${mr.title}` : label(mode);
}

const options = computed(() =>
  modes.value.map((mode) => ({ value: mode.view, label: viewLabel(mode), title: title(mode), testId: `tab-view-${mode.view}` })),
);

const mrLabel = computed(() => current.value === 'mr' ? t('agents.sessionView.history') : title(sessionViewModes.find((mode) => mode.view === 'mr')!));

const selected = computed({
  get: () => current.value,
  set: (view: string | string[] | null | undefined) => {
    if (typeof view === 'string') showView(props.panel.id, view as SessionView);
  },
});

const modeOf = (view: string) => sessionViewModes.find((mode) => mode.view === view);
const actionOf = (view: string) => modeOf(view)?.action ?? '';
const ICONS = { channel: MessagesSquare, terminal: SquareTerminal, chat: MessageSquare, mr: GitPullRequest, diff: FileDiff };
const iconOf = (view: string) => ICONS[view as SessionView];
</script>

<template>
  <template v-if="minimal">
    <VButton v-if="history && isAvailable(panel.id, 'mr')" v-tooltip="mrLabel" class="diff-button" text severity="secondary" size="small" :aria-label="mrLabel" data-testid="tab-view-mr" @click="panel.setActive(); showView(panel.id, current === 'mr' ? 'terminal' : 'mr')">
      <ArrowLeft v-if="current === 'mr'" :size="15" /><GitPullRequest v-else :size="15" />
      <span v-if="current === 'mr'">{{ t('agents.sessionView.history') }}</span>
    </VButton>
    <VButton v-if="worktree && (!history || isAvailable(panel.id, 'diff'))" v-tooltip="diffLabel" class="diff-button" text severity="secondary" size="small" :aria-label="diffLabel" :aria-pressed="history ? undefined : current === 'diff'" data-testid="tab-view-diff" @click="panel.setActive(); showView(panel.id, current === 'diff' ? talkViewOf(panel.id) : 'diff')">
      <template v-if="history && current === 'diff'"><ArrowLeft :size="15" />{{ t('agents.sessionView.history') }}</template>
      <span v-else class="diff-stat" aria-hidden="true"><FileDiff :size="15" /><span v-if="summary?.files">{{ summary.files }}</span></span>
    </VButton>
  </template>
  <span v-else-if="!minimal && modes.length > 1" class="modes" :data-compact="compact || undefined" data-testid="tab-mr" @pointerdown.stop @dblclick.stop @click.stop="panel.setActive()">
    <VSelectButton v-model="selected" class="switch" :options="options" :label="t('agents.sessionView.switcher')">
      <template #option="{ option }">
        <span class="mode" :data-current="option.value === current || undefined" :data-pending="active && pendingLeadsTo(actionOf(option.value)) || undefined">
          <component :is="iconOf(option.value)" class="glyph" :size="14" aria-hidden="true" />
          <span class="name">{{ option.label }}</span>
        </span>
      </template>
    </VSelectButton>
  </span>
</template>

<style scoped>
.diff-button.p-button { flex: none; width: auto; min-width: 28px; padding-inline: var(--vr-space-2); }
.diff-button[aria-pressed='true'] { background: var(--vr-color-nav-active); color: var(--vr-color-text); }
.diff-stat { display: inline-flex; align-items: center; gap: 5px; font: 500 var(--vr-font-size-xs)/1 var(--vr-font-mono); white-space: nowrap; }

.modes {
  display: inline-flex;
  flex: none;
  align-items: center;
}

.mode {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  padding: 0 var(--vr-space-1);
  white-space: nowrap;
  border-radius: var(--vr-radius-sm);
}

.glyph {
  display: none;
  flex: none;
}

.modes[data-compact] .glyph {
  display: block;
}

.modes[data-compact] .mode:not([data-current]) .name {
  display: none;
}

.mode[data-pending='true'] {
  box-shadow: inset 0 0 0 1px var(--vr-color-accent);
}

:root[data-vr-viewport='phone'] .modes {
  display: flex;
  flex: 1 1 100%;
  min-width: 0;
}

:root[data-vr-viewport='phone'] .switch {
  flex: 1 1 auto;
  min-width: 0;
}

:root[data-vr-viewport='phone'] .name {
  overflow: hidden;
  text-overflow: ellipsis;
}
</style>
