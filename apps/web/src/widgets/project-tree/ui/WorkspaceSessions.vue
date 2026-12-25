<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { StatusIcon, useBerth, useExternalSessions, useSessionDock } from '../../../entities/session';
import { isDesktop } from '../../../bridge';
import { reopenFirstRun } from '../../../shared/model/firstRun';
import { openLeaf, sessionFiltersActive, useWorkTree, workspaceSessionQuery, type WorkNode } from '../../../features/work-tree';
import { OpenChannelAction } from '../../../features/attention';
import { ProjectActions, WorkspaceActions } from '../../../features/manage-workspace';
import { startCreate } from '../../../features/new-session';
import { CleanupBadge } from '../../../features/cleanup';
import { channelKeyOf } from '../../../entities/jira-issue';
import { WorktreeBadge, openReview, pipelineTone } from '../../../entities/merge-request';
import { FolderGit2, Plus } from '../../../shared/ui/icons';
import { VButton, VEmptyState, VMiddleTruncate, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';
import ExplorerTree from '../../../shared/ui/explorer-tree/ExplorerTree.vue';
import ArchivedExternalRow from './ArchivedExternalRow.vue';
import ArchivedRow from './ArchivedRow.vue';
import EndedRow from './EndedRow.vue';
import ExternalSessionRow from './ExternalSessionRow.vue';
import SessionRow from './SessionRow.vue';
import MarkdownPicker from './MarkdownPicker.vue';
import WorkItemActions from './WorkItemActions.vue';
import WorkspaceWorktreeMark from './WorkspaceWorktreeMark.vue';

const list = useTemplateRef<{ focus: () => void; revealCursor: () => Promise<HTMLElement | undefined> }>('list');
const actionRow = shallowRef<string | null>(null);
function trackFocus(event: FocusEvent) {
  actionRow.value = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>('[data-row-id]')?.dataset.rowId ?? null : null;
}
function leaveList(event: FocusEvent) {
  if (event.currentTarget instanceof HTMLElement && !event.currentTarget.contains(event.relatedTarget instanceof Node ? event.relatedTarget : null)) actionRow.value = null;
}
const props = defineProps<{ focus?: boolean; pinned?: boolean; rows?: WorkNode[] }>();
const phone = useIsPhone();
const berth = useBerth();
const noProjects = computed(() => !!berth && berth.entities.value.workspaces.size > 0 && berth.entities.value.projects.size === 0);
const filtering = computed(() => !props.focus && (!!workspaceSessionQuery.value.trim() || sessionFiltersActive.value));
const { workspaceRows, focusRows, pinnedRows } = useWorkTree();
const dock = useDock();
const sessions = useSessionDock();
const opened = sessions.openSessionKeys;
const external = useExternalSessions();
const selected = computed(() => {
  const key = dock.activeKey.value;
  return key ? external?.terminalOf.value.get(key) ?? key : null;
});

async function rowMenu(event: KeyboardEvent) {
  if (event.key === 'Escape' && event.target instanceof HTMLButtonElement && event.target.closest('.custom')) {
    event.preventDefault();
    list.value?.focus();
    return;
  }
  const context = event.key === 'ContextMenu' || (event.key === 'F10' && event.shiftKey);
  if (!context && event.key !== 'ArrowRight') return;
  if (!(event.currentTarget instanceof HTMLElement) || event.target !== event.currentTarget) return;
  const current = event.currentTarget.querySelector<HTMLElement>('.custom[data-cursor="true"]');
  if (!current) return;
  if (!context && !current.querySelector('button:not(.row-button):not(:disabled)')) return;
  event.preventDefault();
  const node = await list.value?.revealCursor();
  if (!node) return;
  const row = node.querySelector<HTMLElement>('.row-button');
  if (row && context) {
    const { left, bottom } = row.getBoundingClientRect();
    if (!row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: left, clientY: bottom }))) return;
  }
  const action = node.querySelector<HTMLButtonElement>('button:not(.row-button):not(:disabled)');
  if (action) {
    row?.focus();
    action.focus();
  }
}

async function activate(node: WorkNode, split: boolean) {
  if (node.kind === 'ended-session' || node.kind === 'archived') {
    const row = await list.value?.revealCursor();
    if (row?.dataset.rowId !== node.id) return;
    const target = row.querySelector<HTMLButtonElement>(`[data-testid="${node.kind === 'archived' ? 'archived-restore' : 'ended-open'}"]`);
    if (node.kind === 'ended-session') target?.click();
    else target?.focus();
  } else openLeaf(node, split);
}
</script>

<template>
  <ExplorerTree ref="list" class="workspace-sessions" :class="{ compact: props.focus }" row-navigation :directory="!props.focus && !phone" :nodes="props.rows ?? (props.pinned ? pinnedRows : props.focus ? focusRows : workspaceRows)" :selected="selected" :label="t(props.pinned ? 'workbench.focus.pinned' : 'workbench.tabSessions')" :reveal-all="!props.focus && (!!workspaceSessionQuery.trim() || sessionFiltersActive)" :storage-key="props.pinned ? 'berth.sidebar.pinned.groups' : props.focus ? 'berth.sidebar.focus.groups' : 'berth.workspace.sessions.groups'" :test-id="props.pinned ? 'pinned-sessions' : 'workspace-sessions'" @open="activate" @keydown="rowMenu" @focusin="trackFocus" @focusout="leaveList">
    <template v-if="$slots.heading" #heading="{ node }">
      <slot name="heading" :node="node" />
    </template>
    <template #row="{ node }">
      <SessionRow v-if="node.kind === 'session' && node.data?.session" workspace :cursor="actionRow === node.id" :session="node.data.session" :linked="node.data.linked" :shown="node.data.shown" :mark="node.data.providerMark" :mr="node.data.mr" :focus="props.focus" :work-item="node.data.workItem" :coordinator="node.data.coordinator" :where="node.data.context" :ambiguous="node.data.ambiguous" :when="node.data.when?.()" :background="!opened.has(node.data.session.key)" :active="node.data.session.key === selected" @return-focus="list?.focus()" @open="split => openLeaf(node, split)" @open-conversation="node.data.linked && sessions.openLinkedConversation(node.data.session, node.data.linked)" />
      <ExternalSessionRow v-else-if="node.kind === 'external' && node.data?.external" workspace :session="node.data.external" :where="node.data.context" :ambiguous="node.data.ambiguous" :when="node.data.when?.()" :active="node.id.replace(/^recent:/, '') === dock.activeKey.value" @return-focus="list?.focus()" @open="split => openLeaf(node, split)" />
      <EndedRow v-else-if="node.kind === 'ended-session' && node.data?.session" workspace :cursor="actionRow === node.id" :session="node.data.session" :shown="node.data.shown" :mark="node.data.providerMark" :where="node.data.context" :ambiguous="node.data.ambiguous" :when="phone ? node.data.when?.() : undefined" />
      <ArchivedRow v-else-if="node.kind === 'archived' && node.data?.session" workspace :cursor="actionRow === node.id" :session="node.data.session" :mark="node.data.providerMark" :where="node.data.context" />
      <ArchivedExternalRow v-else-if="node.kind === 'archived-external' && node.data?.external" workspace :cursor="actionRow === node.id" :session="node.data.external" :where="node.data.context" @open="split => openLeaf(node, split)" />
    </template>
    <template v-if="!props.focus" #leaf="{ node }">
      <span class="label" :data-kind="node.kind"><VMiddleTruncate v-if="node.kind === 'worktree'" :text="node.label" /><template v-else>{{ node.label }}</template></span>
    </template>
    <template v-if="!props.focus" #badges="{ node }">
      <template v-if="node.kind === 'worktree' && node.data?.worktree">
        <CleanupBadge v-if="!node.data.worktree.main" :worktree-id="node.data.worktree.id" />
        <WorkspaceWorktreeMark v-if="!node.data.worktree.main" :worktree-id="node.data.worktree.id" />
        <WorktreeBadge :path="node.data.worktree.path" :branch="node.data.worktree.branch" :summary="node.data.worktreeMr" @open="ref => openReview(ref)"><template #pipeline="{ pipeline }"><StatusIcon v-if="pipeline !== 'none'" :tone="pipelineTone(pipeline)" /></template></WorktreeBadge>
      </template>
    </template>
    <template v-if="!props.focus" #actions="{ node }">
      <template v-if="node.kind === 'worktree' && node.data?.worktree">
        <OpenChannelAction v-if="node.data.projectName" :channel-key="channelKeyOf(node.data.projectName, node.data.worktree.branch)" variant="icon" />
        <MarkdownPicker :root="node.data.worktree.path" @open="sessions.openFile($event, { worktreeId: node.data.worktree.id })" />
        <VIconButton :label="t('agents.newSession.action')" data-testid="worktree-new-session" @click="startCreate(node.data.worktree.id, true)"><template #icon><Plus :size="14" /></template></VIconButton>
      </template>
      <WorkItemActions v-else-if="node.kind === 'work-item' && node.data?.group" :group="node.data.group" />
      <WorkspaceActions v-else-if="node.kind === 'workspace' && node.data?.workspaceId" :workspace-id="node.data.workspaceId" />
      <ProjectActions v-else-if="node.kind === 'project' && node.data?.projectId" :project-id="node.data.projectId" @resumed="sessions.openWhenListed({ Agent: $event })" @create="startCreate($event, true)" />
    </template>
    <template #empty>
      <VEmptyState
        v-if="!props.pinned && !filtering && isDesktop && noProjects"
        compact
        :icon="FolderGit2"
        :title="t('workbench.emptyTree.title')"
        :description="t('workbench.emptyTree.text')"
        data-testid="workspace-sessions-empty"
      >
        <template #action>
          <VButton size="small" :label="t('workbench.emptyTree.welcome')" data-testid="sidebar-empty-welcome" @click="reopenFirstRun" />
        </template>
      </VEmptyState>
      <p v-else class="empty" role="status" data-testid="workspace-sessions-empty">{{ filtering ? t('workbench.nothingFound') : t('workbench.empty') }}</p>
    </template>
  </ExplorerTree>
</template>

<style scoped>
.workspace-sessions { container: workspace-sessions / inline-size; min-width: 0; }
.workspace-sessions :deep(.guide) { display: none; }
.workspace-sessions :deep(.row-button) { padding-block: var(--vr-space-2); }
.workspace-sessions.compact :deep(.row-button) { padding-block: var(--vr-space-1); }
.workspace-sessions.compact :deep(.session-location .title),
.workspace-sessions.compact :deep(.session-location .where) { display: block; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.workspace-sessions:not(:focus-within) :deep(.node[data-cursor='true']:not([data-selected='true'])) { background: transparent; }
.workspace-sessions :deep(.node[data-selected='true']) { box-shadow: inset 2px 0 var(--vr-color-accent); }
.workspace-sessions :deep(.node[data-selected='true'] .row-button[data-active]) { background: none; }
.workspace-sessions :deep(.row-button[aria-current='true'] .title) { font-weight: 700; }
.workspace-sessions:not(.compact):focus-visible :deep(.node[data-cursor='true'] .session-location :is(.title, .where)) {
  display: block;
  white-space: normal;
  overflow-wrap: anywhere;
}
.workspace-sessions :deep(.session .more) { pointer-events: none; }
.workspace-sessions :deep(.session:is(:hover, :focus-within) .more) { pointer-events: auto; }
.workspace-sessions :deep(.session:is(:hover, :focus-within) .more.conversation) { background: var(--vr-color-surface); }
.workspace-sessions:not(.compact) :deep(.node.group > .toggle > .label) { min-width: 0; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.workspace-sessions :deep(.node[data-kind='worktree'] .label) { font-family: var(--vr-font-mono); font-size: var(--vr-font-size-xs); }
.empty { padding: var(--vr-space-2); margin: 0; font-size: var(--vr-font-size-label); color: var(--vr-color-text-muted); }
</style>
