<script setup lang="ts">
import { computed, onMounted, onUnmounted, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { knownMr, lookupMr, numberLabel } from '../../../entities/merge-request';
import { useBerth } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { pendingKey } from '../../../shared/lib/commands/dispatcher';
import { VButton, vTooltip } from '../../../shared/ui/kit';
import { ArrowLeft, FileDiff } from '../../../shared/ui/icons';
import { discoverableViews, isAvailable, sessionViewModes, showView, talkViewOf, viewOf, worktreeOf, type SessionView } from '../model/sessionView';
import { sessionViewIcon } from './sessionViewIcon';
import { changesSummary, lookupChanges } from '../model/worktreeChanged';

const props = defineProps<{ panel: DockviewPanelApi; active: boolean; minimal?: boolean; history?: boolean; chordOnly?: boolean }>();

const emit = defineEmits<{ select: [] }>();
const berth = useBerth();
const worktree = computed(() => worktreeOf(props.panel.id));
const current = computed(() => viewOf(props.panel.id));
const summary = computed(() => worktree.value ? changesSummary(worktree.value.path) : undefined);
const changesTitle = computed(() => {
  const base = summary.value
    ? `${t('agents.sessionView.diff')} · ${t('forge.diff.fileCount', { count: summary.value.files })} · +${summary.value.additions} −${summary.value.deletions}`
    : t('agents.sessionView.diff');
  const shortcut = shortcutLabel('session.view.diff');
  return shortcut ? t('agents.sessionView.withShortcut', { name: base, shortcut }) : base;
});
const diffLabel = computed(() => props.history && current.value === 'diff' ? t('agents.sessionView.history') : changesTitle.value);

let refresh: number | undefined;
onMounted(() => {
  if (props.chordOnly) return;
  refresh = window.setInterval(() => {
    if (props.active && !document.hidden && worktree.value) lookupChanges(worktree.value.path);
  }, 5_000);
});
onUnmounted(() => window.clearInterval(refresh));

watch(
  () => [worktree.value?.path, worktree.value?.branch, berth?.sessions.value.get(props.panel.id)?.status, props.active] as const,
  ([path, branch]) => {
    if (props.chordOnly || !path || !branch) return;
    void lookupMr(path, branch);
    lookupChanges(path);
  },
  { immediate: true },
);

const modes = computed(() => discoverableViews(props.panel.id, true));
const historyMr = sessionViewModes.find((mode) => mode.view === 'mr');
const pendingMenuModes = computed(() =>
  props.active
    ? discoverableViews(props.panel.id, false).flatMap((mode) => {
        if (!props.chordOnly && (mode.view === 'diff' || (props.history && mode.view === 'mr'))) return [];
        const key = pendingKey(mode.action);
        return key ? [{ ...mode, key }] : [];
      })
    : [],
);
const pendingMrKey = computed(() => (props.active ? pendingKey('session.view.mr') : null));
const pendingDiffKey = computed(() => (props.active ? pendingKey('session.view.diff') : null));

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
  emit('select');
}
</script>

<template>
  <template v-if="minimal || chordOnly">
    <span v-if="active && pendingMenuModes.length" class="chord-hint" role="status" data-testid="session-view-chord-hint">
      <span v-for="mode in pendingMenuModes" :key="mode.view" class="chord-item">
        <kbd class="chord-key">{{ mode.key }}</kbd>
        <span>{{ t(mode.label) }}</span>
      </span>
    </span>
    <template v-if="minimal">
      <VButton v-if="history && isAvailable(panel.id, toggleTarget('mr'))" v-tooltip="mrLabel" class="diff-button" text severity="secondary" size="small"
        :aria-label="mrLabel" :data-pending="Boolean(pendingMrKey) || undefined" data-testid="tab-view-mr" @click="select(toggleTarget('mr'))">
        <ArrowLeft v-if="current === 'mr'" :size="16" /><component :is="sessionViewIcon.mr" v-else :size="16" />
        <span v-if="current === 'mr'">{{ t('agents.sessionView.history') }}</span>
        <kbd v-if="pendingMrKey" class="chord-key">{{ pendingMrKey }}</kbd>
      </VButton>
      <VButton v-if="isAvailable(panel.id, history ? toggleTarget('diff') : 'diff')" v-tooltip="diffLabel" class="diff-button" text severity="secondary" size="small"
        :aria-label="diffLabel" :aria-pressed="history ? undefined : current === 'diff'" :data-pending="Boolean(pendingDiffKey) || undefined" data-testid="tab-view-diff" @click="select(toggleTarget('diff'))">
        <template v-if="history && current === 'diff'"><ArrowLeft :size="16" />{{ t('agents.sessionView.history') }}</template>
        <span v-else class="diff-stat" aria-hidden="true"><FileDiff :size="16" /><span v-if="summary?.files">{{ summary.files }}</span></span>
        <kbd v-if="pendingDiffKey" class="chord-key">{{ pendingDiffKey }}</kbd>
      </VButton>
    </template>
  </template>
  <div v-else-if="modes.length" class="modes" role="group" :aria-label="t('agents.sessionView.switcher')" data-testid="tab-mr"
    @pointerdown.stop @dblclick.stop>
    <VButton v-for="mode in modes" :key="mode.view" v-tooltip="title(mode)" text severity="secondary" class="mode"
      :aria-pressed="mode.view === current" :data-testid="`tab-view-${mode.view}`"
      :data-pending="active && Boolean(pendingKey(mode.action)) || undefined" @click.stop="select(mode.view)">
      <component :is="sessionViewIcon[mode.view]" :size="16" aria-hidden="true" />
      {{ t(mode.label) }}
      <span v-if="mode.view === 'diff' && summary" class="change-counts" data-testid="session-change-counts">
        <span>{{ t('forge.diff.fileCount', { count: summary.files }) }}</span>
        <span class="add">+{{ summary.additions }}</span>
        <span class="del">−{{ summary.deletions }}</span>
      </span>
    </VButton>
  </div>
</template>

<style scoped>
.diff-button.p-button { flex: none; width: auto; min-width: 28px; padding-inline: var(--vr-space-2); }
.diff-button[aria-pressed='true'] { background: var(--vr-color-nav-active); color: var(--vr-color-text); }
.diff-stat { display: inline-flex; align-items: center; gap: 5px; font: 500 var(--vr-font-size-xs)/1 var(--vr-font-mono); }

.modes {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-1);
  margin-bottom: var(--vr-space-2);
}
.mode.p-button {
  flex: 1 1 auto;
  border-radius: var(--vr-radius-full);
  min-height: var(--vr-size-touch);
  color: var(--vr-color-text-muted);
}
.mode.p-button[aria-pressed='true'] {
  color: var(--vr-color-text);
  background: var(--vr-color-nav-active);
}
.mode.p-button:has(.change-counts) { flex-basis: 100%; flex-wrap: wrap; }
.change-counts {
  display: inline-flex;
  gap: var(--vr-space-2);
  font-size: var(--vr-font-size-label);
  font-variant-numeric: tabular-nums;
  white-space: nowrap;
}
.add { color: var(--vr-color-success); }
.del { color: var(--vr-color-danger); }

.diff-button[data-pending='true'],
.mode[data-pending='true'] { box-shadow: inset 0 0 0 1px var(--vr-color-accent); }

.chord-hint {
  position: absolute;
  top: calc(100% + var(--vr-space-1));
  right: var(--vr-space-3);
  z-index: 6;
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  max-width: calc(100% - var(--vr-space-6));
  padding: var(--vr-space-1) var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  box-shadow: var(--vr-shadow-card);
  white-space: nowrap;
  pointer-events: none;
}

.chord-item {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
}

.chord-key {
  font: 600 var(--vr-font-size-2xs)/1.2 var(--vr-font-mono);
  padding: 1px 4px;
  color: var(--vr-color-accent);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
}
</style>
