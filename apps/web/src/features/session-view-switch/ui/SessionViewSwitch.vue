<script setup lang="ts">
import { computed, onMounted, onUnmounted, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { knownMr, lookupMr, numberLabel } from '../../../entities/merge-request';
import { useBerth } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { pendingLeadsTo } from '../../../shared/lib/commands/dispatcher';
import { VButton, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { ArrowLeft, FileDiff } from '../../../shared/ui/icons';
import { discoverableViews, isAvailable, sessionViewModes, showView, talkViewOf, viewOf, worktreeOf, type SessionView } from '../model/sessionView';
import { sessionViewIcon } from './sessionViewIcon';
import { changesSummary, lookupChanges } from '../model/worktreeChanged';

const props = defineProps<{ panel: DockviewPanelApi; active: boolean; minimal?: boolean; history?: boolean }>();

const berth = useBerth();
const worktree = computed(() => worktreeOf(props.panel.id));
const current = computed(() => viewOf(props.panel.id));
const summary = computed(() => worktree.value ? changesSummary(worktree.value.path) : undefined);
const changesTitle = computed(() => summary.value
  ? `${t('agents.sessionView.diff')} · ${t('forge.diff.fileCount', { count: summary.value.files })} · +${summary.value.additions} −${summary.value.deletions}`
  : t('agents.sessionView.diff'));
const diffLabel = computed(() => props.history && current.value === 'diff' ? t('agents.sessionView.history') : changesTitle.value);

let refresh: number | undefined;
onMounted(() => {
  refresh = window.setInterval(() => {
    if (props.active && !document.hidden && worktree.value) lookupChanges(worktree.value.path);
  }, 5_000);
});
onUnmounted(() => window.clearInterval(refresh));

watch(
  () => [worktree.value?.path, worktree.value?.branch, berth?.sessions.value.get(props.panel.id)?.status, props.active] as const,
  ([path, branch]) => {
    if (!path || !branch) return;
    void lookupMr(path, branch);
    lookupChanges(path);
  },
  { immediate: true },
);

const modes = computed(() => discoverableViews(props.panel.id, true));
const historyMr = sessionViewModes.find((mode) => mode.view === 'mr');

function title(mode: (typeof sessionViewModes)[number]): string {
  const name = t(mode.label);
  const shortcut = shortcutLabel(mode.action);
  const label = shortcut ? t('agents.sessionView.withShortcut', { name, shortcut }) : name;
  const mr = mode.view === 'mr' && worktree.value ? knownMr(worktree.value.path, worktree.value.branch) : null;
  return mr ? `${label}\n${numberLabel(mr)} ${mr.title}` : label;
}

const mrLabel = computed(() => current.value === 'mr' ? t('agents.sessionView.history') : historyMr ? title(historyMr) : t('agents.sessionView.mr'));

function toggleTarget(view: 'mr' | 'diff'): SessionView {
  if (current.value !== view) return view;
  return props.history ? 'chat' : talkViewOf(props.panel.id);
}

function select(view: SessionView) {
  props.panel.setActive();
  showView(props.panel.id, view);
}
</script>

<template>
  <template v-if="minimal">
    <VButton v-if="history && isAvailable(panel.id, toggleTarget('mr'))" v-tooltip="mrLabel" class="diff-button" text severity="secondary" size="small"
      :aria-label="mrLabel" data-testid="tab-view-mr" @click="select(toggleTarget('mr'))">
      <ArrowLeft v-if="current === 'mr'" :size="16" /><component :is="sessionViewIcon.mr" v-else :size="16" />
      <span v-if="current === 'mr'">{{ t('agents.sessionView.history') }}</span>
    </VButton>
    <VButton v-if="isAvailable(panel.id, history ? toggleTarget('diff') : 'diff')" v-tooltip="diffLabel" class="diff-button" text severity="secondary" size="small"
      :aria-label="diffLabel" :aria-pressed="history ? undefined : current === 'diff'" data-testid="tab-view-diff" @click="select(toggleTarget('diff'))">
      <template v-if="history && current === 'diff'"><ArrowLeft :size="16" />{{ t('agents.sessionView.history') }}</template>
      <span v-else class="diff-stat" aria-hidden="true"><FileDiff :size="16" /><span v-if="summary?.files">{{ summary.files }}</span></span>
    </VButton>
  </template>
  <div v-else-if="modes.length" class="modes" role="group" :aria-label="t('agents.sessionView.switcher')" data-testid="tab-mr"
    @pointerdown.stop @dblclick.stop>
    <VIconButton v-for="mode in modes" :key="mode.view" :tip="title(mode)" class="mode"
      :label="t(mode.label)" :aria-pressed="mode.view === current" :data-testid="`tab-view-${mode.view}`"
      :data-pending="active && pendingLeadsTo(mode.action) || undefined" @click.stop="select(mode.view)">
      <template #icon><component :is="sessionViewIcon[mode.view]" :size="16" aria-hidden="true" /></template>
    </VIconButton>
  </div>
</template>

<style scoped>
.diff-button.p-button { flex: none; width: auto; min-width: 28px; padding-inline: var(--vr-space-2); }
.diff-button[aria-pressed='true'] { background: var(--vr-color-nav-active); color: var(--vr-color-text); }
.diff-stat { display: inline-flex; align-items: center; gap: 5px; font: 500 var(--vr-font-size-xs)/1 var(--vr-font-mono); }

.modes {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 1px;
}

.mode.p-button {
  flex: none;
  inline-size: 34px;
  min-inline-size: 34px;
  block-size: 40px;
  min-block-size: 40px;
  padding: 0;
  color: var(--vr-color-text-muted);
}

@container session-header (width >= 360px) {
  :root[data-vr-viewport='phone'] .mode.p-button {
    min-inline-size: var(--vr-size-touch);
    min-block-size: var(--vr-size-touch);
  }
}

.mode.p-button[aria-pressed='true'] {
  color: var(--vr-color-text);
  background: var(--vr-color-nav-active);
}

.mode[data-pending='true'] { box-shadow: inset 0 0 0 1px var(--vr-color-accent); }
</style>
