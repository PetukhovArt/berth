<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, useTemplateRef, watch } from 'vue';
import { Check, Ellipsis, FolderPlus, GitPullRequestDraft, MessageSquare, Plus, RefreshCw, Search, TriangleAlert, X } from '../../../shared/ui/icons';
import WorkspaceDivider from './WorkspaceDivider.vue';
import WorkspacePanes from './WorkspacePanes.vue';
import WorkspaceSessions from './WorkspaceSessions.vue';
import { tabIcons } from '../model/tabIcons';
import { tabBadgeSeverity } from '../model/tabBadge';
import { sidebarSearchRequests } from '../../../shared/model/sidebar';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { VBadge, VButton, VContextMenu, VSelect, VSelectButton, VTag, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import ArchivedExternalRow from './ArchivedExternalRow.vue';
import ArchivedRow from './ArchivedRow.vue';
import EndedRow from './EndedRow.vue';
import ExternalSessionRow from './ExternalSessionRow.vue';
import MarkdownPicker from './MarkdownPicker.vue';
import SessionRow from './SessionRow.vue';
import SessionViewControls from './SessionViewControls.vue';
import WorkspaceWorktreeMark from './WorkspaceWorktreeMark.vue';
import WorkItemActions from './WorkItemActions.vue';
import { useExternalSessions, NavNotices, openChannelFor, StatusIcon, useOpenWorkspace, useSessionDock } from '../../../entities/session';
import { ProjectActions, WorkspaceActions, RepoActions } from '../../../features/manage-workspace';
import { channelKeyOf, TypeIcon } from '../../../entities/jira-issue';
import { openRules } from '../../../entities/rule';
import { openApps } from '../../../entities/app';
import { CleanupBadge } from '../../../features/cleanup';
import { openUrl, type InboxItem } from '../../../shared/api/connectors/api';
import { ArchitectureAction, openArchitecture, useArchitecture } from '../../../features/architecture';
import { MrSessionNotice, OpenInSessionAction, useOpenInSession } from '../../../features/open-in-session';
import { numberLabel, pipelineLabel, pipelineTone, itemId, WorktreeBadge, openReview } from '../../../entities/merge-request';
import { t } from '../../../shared/lib/i18n/i18n';
import ExplorerTree from '../../../shared/ui/explorer-tree/ExplorerTree.vue';
import { useDock } from '../../../shared/model/dock';
import { InboxReturn, useInboxSidebarContext, OpenChannelAction, useMrChannelKey } from '../../../features/attention';
import { ChannelsSection } from '../../../features/channels';
import { startCreate } from '../../../features/new-session';
import { openLeaf, type ReviewMeta, type ReviewVerdict, type WorkNode, activeSessionView, activeSessionViewId, sessionQuickFilters, sessionLayout, sessionFiltersActive, treeProjectsCollapsed, treeQuery, treeTab, useWorkTree } from '../../../features/work-tree';

import { reopenFirstRun } from '../../../shared/model/firstRun';
import SectionToggle from '../../../shared/ui/SectionToggle.vue';
import UiInput from '../../../shared/ui/UiInput.vue';
const props = withDefaults(defineProps<{ tabsShown?: readonly string[]; withInbox?: boolean }>(), { tabsShown: undefined, withInbox: true });
const phone = useIsPhone();

const dock = useDock();
const sessions = useSessionDock();
const { berth, nodes, projectNodes, tabs, activeTab, workspaceCounts } = useWorkTree();
const shownTabs = computed(() => (props.tabsShown ? tabs.value.filter((tab) => props.tabsShown?.includes(tab.id)) : tabs.value));

const tabOptions = computed(() => shownTabs.value.map((tab) => ({ value: tab.id, label: tab.label, title: tab.count ? `${tab.label} · ${tab.title}` : tab.label, testId: `tree-tab-${tab.id}` })));
const tabCount = (id: string) => tabs.value.find((tab) => tab.id === id);

function selectTab(id: string | string[] | null) {
  const tab = typeof id === 'string' ? tabs.value.find((candidate) => candidate.id === id) : undefined;
  if (tab) treeTab.value = tab.id;
}

const projectOptions = computed(() => [...(berth?.entities.value.projects.values() ?? [])]);
const treeShown = computed(() => activeSessionView.value.group === 'worktree' || (activeSessionView.value.group === 'layout' && sessionLayout.value === 'tree'));
const filtering = computed(() => treeQuery.value.trim().length > 0);
const projectsOpen = computed(() => !treeProjectsCollapsed.value || filtering.value);
const external = useExternalSessions();
const opened = computed(() => {
  const api = dock.api.value;
  return dock.shown.value.size && api ? new Set(api.panels.map((panel) => panel.id)) : new Set<string>();
});
const selected = computed(() => {
  const key = dock.activeKey.value;
  return key ? (external?.terminalOf.value.get(key) ?? key) : null;
});

const archMenu = useTemplateRef<InstanceType<typeof VContextMenu>>('archMenu');
const archItem = shallowRef<{ item: InboxItem; review?: ReviewMeta } | null>(null);
const { availability: archState } = useArchitecture(() => archItem.value?.item);
const mrSession = useOpenInSession();
const mrChannelKey = useMrChannelKey();
const archItems = computed(() => {
  const target = archItem.value;
  if (!target) return [];
  const { item, review } = target;
  const state = archState.value;
  const items = [{ key: 'open-session', label: t('forge.openSession.action'), title: t('forge.openSession.title'), disabled: !berth || (mrSession.runs.value.get(itemId(item))?.busy ?? false), command: () => void mrSession.open(item, review?.refs) }, { key: 'open-browser', label: t('common.openInBrowser'), title: item.url, disabled: false, command: () => void openUrl(item.url) }, { key: 'open-channel', label: t('attention.channel.open'), title: t('attention.channel.openTitle', { key: mrChannelKey(item) }), disabled: !berth, command: () => void openChannelFor(mrChannelKey(item)) }];
  if (state.status === 'hidden') return items;
  const reason = state.status === 'disabled' ? state.reason : state.status === 'checking' ? t('forge.stratum.checking') : t('forge.stratum.title');
  return [...items, { key: 'architecture', label: t('forge.stratum.action'), title: reason, disabled: state.status !== 'ready', command: () => state.status === 'ready' && openArchitecture(state.params, numberLabel(item)) }];
});

function showArchMenu(event: MouseEvent, item: InboxItem, review?: ReviewMeta) {
  archItem.value = { item, review };
  event.preventDefault();
  archMenu.value?.show(event);
}

const jiraRefs = (review: ReviewMeta | undefined) => review?.refs.filter((ref) => !ref.startsWith('!')).join(', ') ?? '';
const verdictText = (verdict: ReviewVerdict) => (verdict === 'mine' ? t('workbench.review.approvedByMe') : verdict === 'approved' ? t('workbench.review.approved') : t('workbench.review.pending'));
const verdictTitle = (verdict: ReviewVerdict, note: string | undefined) => {
  const base = verdict === 'mine' ? t('workbench.review.approvedByMeTitle') : verdict === 'approved' ? t('workbench.review.approvedTitle') : t('workbench.review.pendingTitle');
  return note ? `${base}\n${note}` : base;
};
const shownTitle =(item: InboxItem) => (item.draft ? item.title.replace(/^(draft:|\[draft\]|\(draft\)|wip:)\s*/i, '') : item.title);

const noProjects = computed(() => !!berth && berth.entities.value.workspaces.size > 0 && berth.entities.value.projects.size === 0);
const projectAdd = useTemplateRef<InstanceType<typeof ProjectActions>>('projectAdd');
const openWorkspace = useOpenWorkspace();
const addWorkspaceId = computed(() => openWorkspace.value ?? berth?.tree.value[0]?.id);

const workspace = computed(() => props.withInbox && activeTab.value === 'sessions');
const mountedSessions = ref(workspace.value);
watch(workspace, (shown) => { if (shown) mountedSessions.value = true; });
const directory = ref(false);
const heightKey = 'berth.sidebar.projects.percent';
const storedHeight = Number(localStorage.getItem(heightKey));
const lastHeight = ref(storedHeight > 0 && storedHeight <= 100 ? storedHeight : 36);
const directoryHeight = ref(lastHeight.value);
function rememberHeight(value: number) {
  if (value > 0) {
    lastHeight.value = value;
    localStorage.setItem(heightKey, String(value));
  }
}
function toggleDirectory() {
  if (directory.value && directoryHeight.value > 0) directory.value = false;
  else {
    directoryHeight.value = lastHeight.value;
    directory.value = true;
  }
}
const controls = useTemplateRef<HTMLElement>('controls');
const directoryHead = useTemplateRef<HTMLElement>('directoryHead');
function directoryRange(grip: HTMLElement): [number, number] {
  return [controls.value!.getBoundingClientRect().bottom, grip.parentElement!.getBoundingClientRect().bottom - directoryHead.value!.offsetHeight - grip.offsetHeight];
}
const rootEl = useTemplateRef<HTMLElement>('rootEl');
type ScrollPosition = { top: number; anchor?: { id: string; offset: number } };
const positions = new Map<string, ScrollPosition>();
function scrollPosition(el: HTMLElement): ScrollPosition {
  const edge = el.getBoundingClientRect().top + el.clientTop;
  const row = Array.from(el.querySelectorAll<HTMLElement>('[data-row-id]')).find((candidate) => {
    const rect = candidate.getBoundingClientRect();
    return rect.bottom > edge && rect.top < edge + el.clientHeight;
  });
  const id = row?.dataset.rowId;
  return { top: el.scrollTop, anchor: id && row ? { id, offset: row.getBoundingClientRect().top - edge } : undefined };
}
function restoreScroll(el: HTMLElement, position?: ScrollPosition) {
  const anchor = position?.anchor;
  const row = anchor && el.querySelector<HTMLElement>(`[data-row-id="${CSS.escape(anchor.id)}"]`);
  if (anchor && row) el.scrollTop += row.getBoundingClientRect().top - el.getBoundingClientRect().top - el.clientTop - anchor.offset;
  else el.scrollTop = position?.top ?? 0;
}
watch(activeTab, (next, prev) => {
  const scrollers = () => rootEl.value?.querySelectorAll<HTMLElement>('[data-workspace-scroll]');
  scrollers()?.forEach((el) => { if (el.clientHeight > 0) positions.set(`${prev}:${el.dataset.workspaceScroll}`, scrollPosition(el)); });
  void nextTick(() => {
    if (activeTab.value === next) scrollers()?.forEach((el) => {
      if (el.clientHeight > 0) restoreScroll(el, positions.get(`${next}:${el.dataset.workspaceScroll}`));
    });
  });
}, { flush: 'sync' });
const panes = useTemplateRef<InstanceType<typeof WorkspacePanes>>('panes');
const viewLabel = computed(() => tabCount(activeTab.value)?.label ?? '');
const searchLabel = computed(() => activeTab.value === 'sessions' ? t('workbench.workspaceSearch') : t('workbench.viewSearch', { view: viewLabel.value }));
const sessionCount = computed(() => workspaceCounts.value.shown === workspaceCounts.value.total ? String(workspaceCounts.value.shown) : `${workspaceCounts.value.shown}/${workspaceCounts.value.total}`);
const listLabel = computed(() => activeSessionView.value.name || t(activeSessionView.value.id === 'projects' ? 'workbench.sessionView.byProject' : activeSessionView.value.id === 'active' ? 'workbench.sessionView.active' : 'workbench.sessionView.recent'));
const filterTitle = computed(() => {
  const shortcut = shortcutLabel('sidebar.search');
  return shortcut ? `${searchLabel.value} (${shortcut})` : searchLabel.value;
});
useInboxSidebarContext(() => {
  const tab = treeTab.value, query = treeQuery.value, expanded = directory.value, manual = panes.value?.manual;
  const layout = sessionLayout.value, savedView = activeSessionViewId.value, filters = sessionQuickFilters.value;
  const scroll = new Map(Array.from(rootEl.value?.querySelectorAll<HTMLElement>('[data-workspace-scroll]') ?? [], (el) => [el.dataset.workspaceScroll, el.scrollTop]));
  return () => {
    treeTab.value = tab;
    treeQuery.value = query;
    directory.value = expanded;
    sessionLayout.value = layout;
    activeSessionViewId.value = savedView;
    sessionQuickFilters.value = filters;
    void nextTick(() => {
      if (panes.value && manual !== undefined) panes.value.manual = manual;
      rootEl.value?.querySelectorAll<HTMLElement>('[data-workspace-scroll]').forEach((el) => { el.scrollTop = scroll.get(el.dataset.workspaceScroll) ?? 0; });
    });
  };
});
const filterInput = useTemplateRef<InstanceType<typeof UiInput>>('filterInput');

function clearFilter() {
  treeQuery.value = '';
  filterInput.value?.focus();
}

function clearFilterButton() {
  treeQuery.value = '';
  filterInput.value?.focus();
}

watch(sidebarSearchRequests, async () => {
  await nextTick();
  filterInput.value?.focus();
});

const moreMenu = useTemplateRef<InstanceType<typeof VContextMenu>>('moreMenu');
const moreItems = computed(() => {
  const items: { key: string; label: string; title?: string; checked?: boolean; command: () => void }[] = [];
  if (phone.value) {
    items.push({ key: 'quick-open', label: t('agents.layouts.quickOpen'), title: t('agents.layouts.quickOpenTitle'), command: () => (dock.switching.value = true) });
    if (berth) items.push({ key: 'metrics', label: t('agents.metrics.title'), title: t('agents.metrics.open'), command: () => sessions.openMetrics() });
    if (berth) items.push({ key: 'rules', label: t('rules.title'), title: t('rules.action.open'), command: openRules });
    if (berth) items.push({ key: 'apps', label: t('apps.title'), title: t('apps.action.open'), command: openApps });
  }
  return items;
});
</script>

<template>
  <section ref="rootEl" class="project-tree" data-testid="project-tree">
    <div class="filter-row">
    <label class="filter">
      <Search :size="14" class="filter-glyph" aria-hidden="true" />
      <UiInput ref="filterInput" class="filter-field vr-outline-field" size="small" v-model="treeQuery" v-tooltip="filterTitle" :placeholder="activeTab === 'sessions' ? t('common.search') : searchLabel" :aria-label="searchLabel" data-testid="tree-filter" @keydown.esc="clearFilter" />
      <VButton v-if="treeQuery" class="icon filter-clear" text severity="secondary" size="small" :aria-label="t('workbench.clearFilter')" data-testid="tree-filter-clear" @click="clearFilterButton">
        <template #icon><X :size="14" /></template>
      </VButton>
    </label>
    <SessionViewControls v-if="!workspace && activeTab === 'sessions'" :projects="projectOptions" />
    </div>
    <div v-if="shownTabs.length > 1" class="head">
      <div class="tabs-box">
        <div v-if="shownTabs.length > 1" class="tabs">
          <VSelect class="compact-view" :model-value="activeTab" :options="tabOptions" option-label="label" option-value="value" :aria-label="t('workbench.workspaceView')" data-testid="workspace-view" @update:model-value="selectTab" />
          <VSelectButton variant="navigation" class="tabs-select" :model-value="activeTab" :options="tabOptions" :label="t('workbench.workspaceView')" @update:model-value="selectTab">
            <template #option="{ option }">
              <component :is="tabIcons[option.value as keyof typeof tabIcons]" :size="13" class="tab-icon" />
              <span class="tab-label">{{ option.label }}</span>
              <VBadge v-if="tabCount(option.value)?.count" :value="tabCount(option.value)?.count" :severity="tabBadgeSeverity(tabCount(option.value)!.tone)" plain :data-testid="`tree-tab-count-${option.value}`" />
            </template>
          </VSelectButton>
        </div>
      </div>
    </div>
    <InboxReturn v-if="withInbox" />
    <WorkspacePanes ref="panes" :label="viewLabel" :inbox-enabled="workspace" :projects-open="directory" @focus-search="filterInput?.focus()">
      <template #default="{ bodyCollapsed }">
      <div v-if="workspace" ref="controls" class="view-controls">
        <span class="view-label" v-tooltip="listLabel">{{ listLabel }}</span>
        <span class="result-count" :aria-label="t('workbench.sessionCount', { count: sessionCount })" data-testid="workspace-session-count">{{ sessionCount }}</span>
        <SessionViewControls caption :projects="projectOptions" />
      </div>
      <div v-if="mountedSessions" v-show="workspace && !bodyCollapsed && (!directory || directoryHeight < 100)" class="scroll" :style="directory ? { flexGrow: 100 - directoryHeight } : undefined" data-workspace-scroll="sessions"><WorkspaceSessions /></div>
      <WorkspaceDivider v-if="workspace && directory && !bodyCollapsed" v-model="directoryHeight" lower :restore="lastHeight" @commit="rememberHeight" controls="workspace-projects" :label="t('workbench.projectsHeight')" :range="directoryRange" data-testid="workspace-projects-divider" />
      <div v-if="activeTab === 'sessions'" ref="directoryHead" class="section-head" :class="{ 'directory-head': workspace && (!directory || bodyCollapsed) }" data-testid="project-tree-head">
        <SectionToggle v-if="workspace" :label="t('workbench.tree')" :expanded="directory && directoryHeight > 0 && !bodyCollapsed" :disabled="bodyCollapsed" data-testid="workspace-directory" @click="toggleDirectory" />
        <SectionToggle v-else-if="treeShown" :label="t('workbench.tree')" :expanded="projectsOpen" :disabled="filtering" data-testid="project-tree-toggle" @click="treeProjectsCollapsed = !treeProjectsCollapsed" />
        <span v-if="!workspace || directory" class="section-actions">
          <VButton v-if="moreItems.length" class="icon more" text severity="secondary" size="small" :aria-label="t('workbench.more')" aria-haspopup="menu" data-testid="tree-more" @click="moreMenu?.show($event)">
            <template #icon><Ellipsis :size="14" /></template>
          </VButton>
          <VButton v-if="addWorkspaceId" v-tooltip="t('agents.project.add')" class="icon" text severity="secondary" size="small" :aria-label="t('agents.project.add')" data-testid="project-add" @click="projectAdd?.openAdd()">
            <template #icon><FolderPlus :size="14" /></template>
          </VButton>
        </span>
      </div>
      <ProjectActions v-if="activeTab === 'sessions' && addWorkspaceId" ref="projectAdd" :workspace-id="addWorkspaceId" bare @added="treeProjectsCollapsed = false" />
      <div v-show="!workspace || (directory && directoryHeight > 0 && !bodyCollapsed)" :id="workspace ? 'workspace-projects' : undefined" class="scroll" :style="workspace ? { flexGrow: directoryHeight } : undefined" data-workspace-scroll="directory">
      <NavNotices />
      <MrSessionNotice v-for="run in mrSession.runs.value.values()" :key="run.id" :run="run">
        <template #project="{ repo }"><RepoActions :repo="repo" /></template>
      </MrSessionNotice>
      <ExplorerTree
        v-show="workspace || activeTab !== 'sessions' || !treeShown || projectsOpen"
        :nodes="workspace ? projectNodes : nodes"
        :directory="workspace"
        :storage-key="workspace ? 'berth.tree.expanded.directory' : `berth.tree.expanded.${activeTab}`"
        :label="t('workbench.tree')"
        :selected="selected"
        :reveal-all="!workspace && (filtering || (activeTab === 'sessions' && sessionFiltersActive))"
        test-id="explorer-tree"
        @open="openLeaf"
      >
        <template #lead="{ node, icon }">
          <StatusIcon v-if="node.kind === 'project' && node.data?.rollup?.total" :status="node.data.rollup.status" :unseen="node.data.rollup.unseen" />
          <component :is="icon" v-else-if="icon" :size="14" class="kind-icon" />
        </template>
        <template #rollup="{ node }">
          <StatusIcon v-if="node.kind !== 'project' && node.data?.rollup?.total" :status="node.data.rollup.status" :unseen="node.data.rollup.unseen" />
          <span v-if="node.data?.pipeline && node.data.pipeline !== 'none'" v-tooltip="pipelineLabel(node.data.pipeline)" class="pipe"><StatusIcon :tone="pipelineTone(node.data.pipeline)" /></span>
        </template>
        <template #leaf="{ node, data }">
          <span v-if="data?.item" class="mr" data-testid="tree-mr-row" :data-mr="`${data.item.project}!${data.item.number}`" @contextmenu="showArchMenu($event, data.item, data.review)">
            <span class="line">
              <span v-if="data.item.draft" v-tooltip="t('forge.draft')" class="draft" :aria-label="t('forge.draft')" data-testid="tree-mr-draft"><GitPullRequestDraft :size="14" /></span>
              <span class="key">{{ numberLabel(data.item) }}</span>
              <VTag v-if="jiraRefs(data.review)" class="refs" :value="jiraRefs(data.review)" rounded data-testid="tree-mr-refs" />
              <span class="title">{{ shownTitle(data.item) }}</span>
            </span>
            <span v-if="data.verdict || data.review?.note || data.item.unresolved_threads || data.item.pipeline !== 'none'" class="meta" data-testid="tree-mr-meta">
              <VTag v-if="data.verdict" v-tooltip="verdictTitle(data.verdict, data.review?.note)" class="verdict" :value="verdictText(data.verdict)" :severity="data.verdict === 'pending' ? 'secondary' : 'success'" rounded data-testid="tree-mr-verdict" />
              <VTag v-else-if="data.review?.note" v-tooltip="data.review.note" class="verdict note" :value="data.review.note" severity="secondary" rounded data-testid="tree-mr-note" />
              <span v-if="data.item.unresolved_threads" v-tooltip="t('forge.unresolvedThreads', { count: data.item.unresolved_threads })" class="threads"><MessageSquare :size="12" />{{ data.item.unresolved_threads }}</span>
              <span v-if="data.item.pipeline !== 'none'" v-tooltip="pipelineLabel(data.item.pipeline)" class="pipe"><StatusIcon :tone="pipelineTone(data.item.pipeline)" /></span>
            </span>
          </span>
          <span v-else-if="data?.issue" class="line" data-testid="tree-issue-row">
            <TypeIcon :type="data.issue.issue_type" />
            <span class="key">{{ data.issue.key }}</span>
            <span class="title">{{ data.issue.summary }}</span>
          </span>
          <span v-else-if="workspace && node.kind === 'worktree'" class="directory-branch">{{ node.label }}</span>
          <span v-else class="line">
            <span class="title">{{ node.label }}</span>
          </span>
        </template>
        <template #row="{ node }">
          <SessionRow
            v-if="node.kind === 'session' && node.data?.session"
            :session="node.data.session"
            :linked="node.data.linked"
            :shown="node.data.shown"
            :mr="node.data.mr"
            :work-item="node.data.workItem"
            :coordinator="node.data.coordinator"
            :active="node.data.session.key === selected"
            :where="node.data.where"
            :when="node.data.when?.()"
            :background="!opened.has(node.data.session.key)"
            @open="(split) => node.data?.session && sessions.openSession(node.data.session, undefined, false, split)"
            @open-conversation="node.data.linked && sessions.openLinkedConversation(node.data.session, node.data.linked)"
          />
          <ExternalSessionRow v-else-if="node.kind === 'external' && node.data?.external" :session="node.data.external" :when="node.data.when?.()" :where="node.data.where" :active="node.id.replace(/^recent:/, '') === dock.activeKey.value" @open="(split) => node.data?.external && sessions.openExternal(node.data.external, split)" />
          <EndedRow v-else-if="node.kind === 'ended-session' && node.data?.session" :session="node.data.session" :where="node.data.where" :shown="node.data.shown" :when="node.data.when?.()" />
          <ArchivedRow v-else-if="node.kind === 'archived' && node.data?.session" :session="node.data.session" :where="node.data.where" />
          <ArchivedExternalRow v-else-if="node.kind === 'archived-external' && node.data?.external" :session="node.data.external" @open="(split) => node.data?.external && sessions.openExternal(node.data.external, split)" />
          <div v-else-if="node.kind === 'review-state' && node.data?.reviewState" v-tooltip="node.data.reviewState.error ?? undefined" class="review-state" :data-error="!!node.data.reviewState.error" role="status" data-testid="review-state">
            <template v-if="node.data.reviewState.error"><TriangleAlert :size="12" /><span class="review-text">{{ node.data.reviewState.error }}</span></template>
            <template v-else><RefreshCw :size="12" class="spin" /><span class="review-text">{{ node.label }}</span></template>
          </div>
          <ul v-else-if="node.kind === 'review-notes' && node.data?.notes" class="review-notes" :aria-label="node.label" data-testid="review-notes">
            <li v-for="(note, index) in node.data.notes" :key="index" v-tooltip="note.text"><b v-if="note.refs.length">{{ note.refs.join(', ') }}</b> {{ note.text }}</li>
          </ul>
        </template>
        <template #badges="{ node }">
          <WorkItemActions v-if="node.kind === 'work-item' && node.data?.group" :group="node.data.group" badge />
          <CleanupBadge v-if="node.kind === 'worktree' && node.data?.worktree && !node.data.worktree.main" :worktree-id="node.data.worktree.id" />
          <WorkspaceWorktreeMark v-if="node.kind === 'worktree' && node.data?.worktree && !node.data.worktree.main" :worktree-id="node.data.worktree.id" />
          <WorktreeBadge v-if="node.kind === 'worktree' && node.data?.worktree" :path="node.data.worktree.path" :branch="node.data.worktree.branch" :summary="node.data.worktreeMr" @open="(ref) => openReview(ref)">
            <template #pipeline="{ pipeline }"><StatusIcon v-if="pipeline !== 'none'" :tone="pipelineTone(pipeline)" /></template>
          </WorktreeBadge>
        </template>
        <template #actions="{ node }">
          <template v-if="node.kind === 'worktree' && node.data?.worktree">
            <OpenChannelAction v-if="node.data.projectName" :channel-key="channelKeyOf(node.data.projectName, node.data.worktree.branch)" variant="icon" />
            <MarkdownPicker :root="node.data.worktree.path" @open="sessions.openFile($event, { worktreeId: node.data.worktree.id })" />
            <VButton v-tooltip="t('agents.newSession.action')" class="icon" text severity="secondary" size="small" :aria-label="t('agents.newSession.action')" data-testid="worktree-new-session" @click="startCreate(node.data.worktree.id, true)">
              <template #icon><Plus :size="14" /></template>
            </VButton>
          </template>
          <WorkItemActions v-else-if="node.kind === 'work-item' && node.data?.group" :group="node.data.group" />
          <WorkspaceActions v-else-if="node.kind === 'workspace' && node.data?.workspaceId" :workspace-id="node.data.workspaceId" />
          <RepoActions v-else-if="node.kind === 'repo' && node.data?.repo" :repo="node.data.repo" />
          <template v-else-if="node.data?.item">
            <OpenInSessionAction :item="node.data.item" :refs="node.data.review?.refs" variant="icon" />
            <ArchitectureAction :item="node.data.item" variant="icon" />
          </template>
          <ProjectActions
            v-else-if="node.kind === 'project' && node.data?.projectId"
            :project-id="node.data.projectId"
            @resumed="sessions.openWhenListed({ Agent: $event })"
            @create="startCreate($event, true)"
          />
        </template>
        <template #empty>
          <div v-if="activeTab === 'sessions' && !filtering && noProjects" class="empty-card" data-testid="tree-empty">
            <span class="empty-title">{{ t('workbench.emptyTree.title') }}</span>
            <span class="empty-text">{{ t('workbench.emptyTree.text') }}</span>
            <div class="empty-actions">
              <VButton size="small" :label="t('workbench.emptyTree.add')" data-testid="tree-empty-add" @click="projectAdd?.openAdd()" />
              <VButton size="small" severity="secondary" :label="t('workbench.emptyTree.welcome')" data-testid="tree-empty-welcome" @click="reopenFirstRun" />
            </div>
          </div>
          <p v-else class="empty" data-testid="tree-empty">{{ filtering ? t('workbench.nothingFound') : t('workbench.empty') }}</p>
        </template>
      </ExplorerTree>
      </div>
      </template>
    </WorkspacePanes>
    <ChannelsSection v-if="withInbox || activeTab === 'sessions'" class="sidebar-channels" :query="activeTab === 'sessions' ? treeQuery : ''" />
    <VContextMenu ref="moreMenu" :model="moreItems">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" v-tooltip="item.title" :data-testid="`tree-more-${item.key}`">
          <span class="more-label">{{ item.label }}</span>
          <Check v-if="item.checked" :size="14" />
        </a>
      </template>
    </VContextMenu>
    <VContextMenu ref="archMenu" :model="archItems">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" v-tooltip="item.title" :data-testid="`mr-menu-${item.key}`">{{ item.label }}</a>
      </template>
    </VContextMenu>
  </section>
</template>

<style scoped>
.project-tree {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  font-size: var(--vr-font-size-label);
  -webkit-user-select: none;
  user-select: none;
}

.project-tree :is(input, textarea, [contenteditable]:not([contenteditable='false'])) {
  -webkit-user-select: text;
  user-select: text;
}

.filter-row {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  margin: var(--vr-space-2) var(--vr-space-1);
}

.filter {
  position: relative;
  flex: 1;
  min-width: 0;
  color: var(--vr-color-nav-muted);
}

.filter .filter-field {
  width: 100%;
  padding-inline: var(--vr-space-6);
}

.filter-glyph,
.filter .filter-clear {
  position: absolute;
  top: 50%;
  transform: translateY(-50%);
}

.filter-glyph {
  z-index: 1;
  inset-inline-start: var(--vr-space-2);
  pointer-events: none;
}

.filter .filter-clear {
  inset-inline-end: var(--vr-space-1);
}

.head {
  display: flex;
  flex: none;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-1);
  padding: var(--vr-space-1) var(--vr-space-1) var(--vr-space-1) var(--vr-space-1);
}

.tabs-box {
  flex: 1;
  min-width: 0;
  container: tabs / inline-size;
}

.tabs {
  display: flex;
}

.tabs-select {
  --vr-segmented-pad: var(--vr-space-1);
  width: 100%;
}

.tab-icon {
  display: none;
  flex: none;
}

.tab-label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.compact-view { display: none; width: 100%; min-width: 0; }
@container tabs (max-width: 248px) {
  .tabs .compact-view { display: flex; }
  .tabs .tabs-select { display: none; }
}
@container tabs (max-width: 322px) {
  .tabs-select :deep([data-testid^='tree-tab-count-']) { display: none; }
  .tabs-select { --vr-segmented-pad: 1px; }
}
.view-label { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; font-weight: 600; }
.directory-branch { min-width: 0; overflow-wrap: anywhere; }
.directory-head { border-top: 1px solid var(--vr-color-border); }
.scroll[data-workspace-scroll="sessions"], #workspace-projects { padding-block: 0; }
[data-workspace-scroll="sessions"]::after, #workspace-projects::after { content: ''; display: block; height: var(--vr-space-2); }
.sidebar-channels { flex: 0 1 auto; min-height: 0; max-height: min(30%, 14em); margin: 0 var(--vr-space-1); overflow: auto; overscroll-behavior: contain; border-top: 1px solid var(--vr-color-border); }
.view-controls { container: sidebar-view-controls / inline-size; display: flex; flex: none; align-items: center; gap: var(--vr-space-1); min-height: 30px; padding-inline: var(--vr-space-2); }
.result-count { margin-inline-end: auto; color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); font-variant-numeric: tabular-nums; }

.icon {
  flex: none;
  width: 22px;
  height: 22px;
}

.icon[aria-pressed='true'],
.icon.more[data-active='true'] {
  color: var(--vr-color-accent);
  background: var(--vr-color-nav-active);
}

.spin {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.scroll {
  flex: 1;
  min-height: 0;
  overflow-x: hidden;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: 0 var(--vr-space-1) var(--vr-space-2);
}


.kind-icon {
  flex: none;
  color: var(--vr-color-text-muted);
}

.scroll :deep(.label[data-kind='worktree']) {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
}

.scroll :deep(.label[data-kind='sessions']),
.scroll :deep(.label[data-kind='mrs']),
.scroll :deep(.label[data-kind='tasks']),
.scroll :deep(.label[data-kind='section']),
.scroll :deep(.label[data-kind='archive']),
.scroll :deep(.label[data-kind='ended']),
.scroll :deep(.label[data-kind='folders']) {
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
  color: var(--vr-color-text-muted);
}

.scroll :deep(.node-actions:has(.inline)),
.extra :deep(.actions:has(.inline)) {
  flex: 1 0 100%;
  padding: 0 var(--vr-space-2) var(--vr-space-2) calc(var(--depth) * var(--indent) + 24px);
  opacity: 1;
}

.scroll :deep(.custom .row) {
  padding-left: var(--vr-space-2);
}

.scroll :deep(.custom .archived .line),
.scroll :deep(.custom .ended .line) {
  padding-left: var(--vr-space-2);
}

.extra {
  padding-left: 12px;
}

.extra :deep(.actions) {
  justify-content: flex-start;
}

.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-1);
  flex: none;
  height: 28px;
  margin-inline: var(--vr-space-1);
}

.section-actions {
  display: inline-flex;
  margin-inline-start: auto;
  flex: none;
  align-items: center;
  gap: 2px;
}

.pipe {
  display: inline-flex;
  flex: none;
}

.pipe :deep(.status-icon) {
  width: 12px;
  height: 12px;
}

.line {
  display: flex;
  flex: 1;
  align-items: center;
  gap: var(--vr-space-1);
  min-width: 0;
}

.mr {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.mr > .line {
  flex: none;
}

.scroll :deep(.node[data-kind='mr'] > .toggle:has(.meta)) {
  height: auto;
  padding-block: var(--vr-space-1);
}

.meta {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}

.key {
  flex: none;
  font-size: var(--vr-font-size-2xs);
  font-variant-numeric: tabular-nums;
  color: var(--vr-color-text-muted);
}

.title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.draft {
  display: inline-flex;
  flex: none;
  margin: 0 calc(7px - var(--vr-space-1)) 0 -21px;
  color: var(--vr-color-text-muted);
}

.threads {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 2px;
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-conflict);
}

.refs,
.verdict {
  flex: none;
  padding: 0 var(--vr-space-1);
  font-size: var(--vr-font-size-2xs);
  font-weight: 400;
}

.verdict.note {
  flex: 0 1 auto;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.review-state {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-1) calc(var(--vr-space-2) + 14px);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}

.review-state[data-error='true'] {
  color: var(--vr-color-danger);
}

.review-text {
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.review-notes {
  margin: 0;
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-1) calc(var(--vr-space-2) + 14px);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  list-style: none;
}

.review-notes li {
  display: -webkit-box;
  overflow: hidden;
  overflow-wrap: anywhere;
  -webkit-line-clamp: 3;
  -webkit-box-orient: vertical;
}

.empty {
  margin: 0;
  padding: var(--vr-space-2) var(--vr-space-3);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.empty-card {
  display: flex;
  flex-direction: column;
  gap: 10px;
  margin: var(--vr-space-2) 0;
  padding: var(--vr-space-4);
  border: 1px dashed var(--vr-color-border-strong);
  border-radius: var(--vr-radius-lg);
}

.empty-title {
  font-weight: 600;
  color: var(--vr-color-text);
}

.empty-text {
  font-size: var(--vr-font-size-xs);
  line-height: 1.5;
  color: var(--vr-color-text-muted);
}

.empty-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}
</style>
