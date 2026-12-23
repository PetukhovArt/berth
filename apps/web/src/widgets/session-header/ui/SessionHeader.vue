<script setup lang="ts">
import { computed, shallowRef, useTemplateRef, watch, type ComponentPublicInstance } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { ContextMeter, createTerminal, HarnessIcon, entitySessionRef, isChat, latestModel, modelLabel, sessionKey, sessionStateOf, StatusDot, StatusIcon, useAgentMessages, useBerth, useContextFill, useExternalSessions, useSessionDock, type AgentKind, type SessionStatus } from '../../../entities/session';
import { knownMr, lookupMr, numberLabel } from '../../../entities/merge-request';
import { discoverableViews, SessionViewSwitch, sessionViewIcon, showConfirmedBackend, showView, viewOf } from '../../../features/session-view-switch';
import { GitStepButton } from '../../../features/git-step';
import TaskNoteButton from './TaskNoteButton.vue';
import CheckpointsButton from './CheckpointsButton.vue';
import RouteButton from './RouteButton.vue';
import ProfileRouteButton from './ProfileRouteButton.vue';
import BackendSwitchButton from './BackendSwitchButton.vue';
import ContinueAsAgentButton from './ContinueAsAgentButton.vue';
import AgentLogButton from './AgentLogButton.vue';
import { OverlapChip } from '../../../features/overlaps';
import { ShareButton } from '../../../features/share-session';
import { VButton, VMenu, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import { ArrowLeftRight, Ellipsis, History, Moon, SquareTerminal, Sun } from '../../../shared/ui/icons';
import { isDark, toggleTheme } from '../../../shared/ui/appearance';
import PhoneMenuButton from '../../../shared/ui/PhoneMenuButton.vue';
import RemoteConnectionStatus from '../../../shared/ui/RemoteConnectionStatus.vue';
import type { MenuAction } from '../../../shared/lib/menuAction';
import { isDesktop } from '../../../bridge';
import { inspectorShown } from '../../../shared/model/inspector';
import { useHeaderFit } from '../model/headerFit';
import { useDefinitionMark } from '../model/definitionMark';
import DefinitionChip from './DefinitionChip.vue';

const props = defineProps<{ panel: DockviewPanelApi; active: boolean }>();
const { t, formatTime } = useI18n();

const MODEL_TAIL = 40;
const KIND_LABEL: Record<AgentKind, string> = { claude: 'Claude Code', codex: 'Codex', cursor: 'Cursor', opencode: 'OpenCode', grok: 'Grok', antigravity: 'Antigravity', acp: 'ACP' };
const FIT_OVERLAP_SHORT = 1;
const FIT_VIEWS_ICONS = 2;
const FIT_METER_PERCENT = 3;
const FIT_LAST = 4;

const berth = useBerth();

const node = computed(() => berth?.sessions.value.get(props.panel.id));
const entities = computed(() => berth?.entities.value);
const external = useExternalSessions();
const terminalId = computed(() => {
  const ref = node.value?.ref;
  return ref && 'Terminal' in ref ? ref.Terminal : undefined;
});
const lapsed = computed(() => {
  const conversation = terminalId.value ? external?.linked.value.get(props.panel.id) : undefined;
  return conversation && !conversation.running ? conversation : undefined;
});

const agent = computed(() => {
  const ref = node.value?.ref;
  return ref && 'Agent' in ref ? entities.value?.agents.get(ref.Agent) : undefined;
});
const worktree = computed(() => {
  const ref = node.value?.ref;
  const worktreeId = ref && 'Agent' in ref ? agent.value?.worktree_id : ref && 'Terminal' in ref ? entities.value?.terminals.get(ref.Terminal)?.worktree_id : undefined;
  return worktreeId ? entities.value?.worktrees.get(worktreeId) : undefined;
});
const project = computed(() => (worktree.value ? entities.value?.projects.get(worktree.value.project_id)?.name : undefined));
const mr = computed(() => (worktree.value ? knownMr(worktree.value.path, worktree.value.branch) : null));

const state = computed(() => sessionStateOf(props.panel.id));
const status = computed<SessionStatus | undefined>(() => state.value?.status ?? node.value?.status);
const tone = computed(() => {
  if (status.value === 'finished' && state.value?.unseen) return 'unseen';
  if (status.value === 'running' || status.value === 'needs_feedback' || status.value === 'terminated' || status.value === 'limit') return { running: 'running', needs_feedback: 'feedback', terminated: 'crashed', limit: 'limit' }[status.value];
  return 'neutral';
});

const statusLabel = computed(() => {
  if (!status.value) return '';
  const failure = state.value?.providerError;
  return failure ? t(`agents.route.errorKind.${failure.kind}`) : t(`agents.status.${status.value}`);
});
const statusText = computed(() => {
  const until = state.value?.limitUntil;
  return until && statusLabel.value ? `${statusLabel.value} · ${t('agents.metrics.resets', { time: formatTime(until) })}` : statusLabel.value;
});

const place = computed(() => [project.value, worktree.value?.branch].filter(Boolean).join(' › '));
const routedFrom = computed(() => {
  const names: string[] = [];
  const seen = new Set<string>();
  let id = agent.value?.routed_from;
  while (id && !seen.has(id)) {
    seen.add(id);
    const previous = entities.value?.agents.get(id);
    if (!previous) break;
    names.push(`${previous.name} (${KIND_LABEL[previous.kind]})`);
    id = previous.routed_from;
  }
  return names.length ? t('agents.route.routedFrom', { name: names.join(' ← ') }) : undefined;
});
const context = useContextFill(() => (node.value && agent.value && !isChat(agent.value) ? sessionKey(node.value.ref) : null));
const messages = useAgentMessages(() => agent.value && !isChat(agent.value) ? agent.value : undefined, MODEL_TAIL, () => status.value);
const modelName = computed(() => {
  const id = latestModel(messages.value) ?? agent.value?.model;
  return id ? modelLabel(id) : undefined;
});
const meta = computed(() =>
  [modelName.value, place.value, mr.value ? numberLabel(mr.value) : undefined, routedFrom.value].filter(Boolean).join(' · '),
);

const definition = useDefinitionMark(() => agent.value?.definition);

const phone = useIsPhone();
const sessionDock = useSessionDock();
const savedHistory = computed<MenuAction | undefined>(() => {
  const owner = agent.value;
  const session = node.value;
  if (!isDesktop || !session || !owner?.session_id || !isChat(owner) || owner.acp_provider !== 'antigravity') return;
  const linked = { harness: 'antigravity', id: owner.session_id } as const;
  return {
    label: t('agents.session.savedAntigravityHistory'),
    icon: History,
    testid: 'session-menu-saved-antigravity-history',
    run: () => {
      if (agent.value?.session_id === linked.id) {
        sessionDock.openExternal({ ...linked, title: t('agents.session.savedHistoryTab', { name: session.name }) }, false, session.key, true);
      }
    },
  };
});

const openingTerminal = shallowRef(false);

async function openWorktreeTerminal() {
  const wt = worktree.value;
  if (!wt || openingTerminal.value) return;
  openingTerminal.value = true;
  try {
    const existing = [...(entities.value?.terminals.values() ?? [])].filter((item) => item.worktree_id === wt.id);
    const taken = new Set(existing.map((item) => item.name));
    let n = 1;
    while (taken.has(`terminal-${n}`)) n++;
    const id = await createTerminal(wt.id, `terminal-${n}`);
    const ref = entitySessionRef(id);
    if (ref) sessionDock.openWhenListed(ref);
  } catch {
  } finally {
    openingTerminal.value = false;
  }
}
const menu = useTemplateRef<InstanceType<typeof VMenu>>('menu');
const sheetOpen = shallowRef(false);
const more = useTemplateRef<ComponentPublicInstance>('more');
const phoneMore = useTemplateRef<ComponentPublicInstance>('phoneMore');
const continueAs = useTemplateRef<InstanceType<typeof ContinueAsAgentButton>>('continueAs');
const backend = useTemplateRef<InstanceType<typeof BackendSwitchButton>>('backend');
const route = useTemplateRef<InstanceType<typeof RouteButton> | InstanceType<typeof ProfileRouteButton>>('route');
const checkpoints = useTemplateRef<InstanceType<typeof CheckpointsButton>>('checkpoints');
const share = useTemplateRef<InstanceType<typeof ShareButton>>('share');
const taskNote = useTemplateRef<InstanceType<typeof TaskNoteButton>>('taskNote');
const agentLog = useTemplateRef<InstanceType<typeof AgentLogButton>>('agentLog');
const gitStep = useTemplateRef<InstanceType<typeof GitStepButton>>('gitStep');
const overlap = useTemplateRef<InstanceType<typeof OverlapChip>>('overlap');
const header = useTemplateRef<HTMLElement>('header');
const titleEl = useTemplateRef<HTMLElement>('titleEl');
const fit = useHeaderFit(header, computed(() => !phone.value), titleEl, FIT_VIEWS_ICONS);
const moreAnchor = computed(() => ((phone.value ? phoneMore.value : more.value)?.$el as HTMLElement | undefined) ?? null);
const last = computed(() => phone.value || fit.value >= FIT_LAST);
let menuAnchor: HTMLElement | null = null;

function defer(entry: MenuAction, anchor: HTMLElement | null) {
  sheetOpen.value = false;
  if (anchor) window.setTimeout(() => entry.run(anchor));
}

const menuGroups = computed<MenuAction[][]>(() => {
  const present = (entries: (MenuAction | null | undefined | false)[]) => entries.filter((entry): entry is MenuAction => !!entry);
  const theme: MenuAction = {
    label: t(isDark.value ? 'commands.action.themeLight' : 'commands.action.themeDark'),
    icon: isDark.value ? Sun : Moon,
    testid: 'session-menu-theme',
    run: toggleTheme,
  };
  if (!phone.value) {
    const current = viewOf(props.panel.id);
    const navigation = discoverableViews(props.panel.id, false)
      .filter(({ view }) => view !== current && view !== 'diff')
      .map((mode): MenuAction => ({
        label: t(mode.label),
        icon: sessionViewIcon[mode.view],
        testid: `session-menu-${mode.view}`,
        run: () => showView(props.panel.id, mode.view),
      }));
    const switchAgent = route.value?.item;
    return [
      isDesktop ? navigation : [...navigation, theme],
      present([last.value && definition.item.value, last.value && overlap.value?.item]),
      present([backend.value?.item, continueAs.value?.item, savedHistory.value, checkpoints.value?.item, agentLog.value?.item,
        switchAgent && { ...switchAgent, label: t('agents.route.openShort'), icon: ArrowLeftRight }]),
      present([share.value?.item, taskNote.value?.item]),
    ].filter((group) => group.length);
  }
  return [
    present([theme, last.value && definition.item.value]),
    present([last.value && continueAs.value?.item, backend.value?.item, route.value?.item]),
    present([savedHistory.value, checkpoints.value?.item, agentLog.value?.item]),
    present([share.value?.item, taskNote.value?.item]),
    present([gitStep.value?.item, phone.value && worktree.value && { label: t('agents.session.newWorktreeTerminal'), icon: SquareTerminal, testid: 'session-header-new-terminal', disabled: openingTerminal.value, run: () => void openWorktreeTerminal() }]),
  ].filter((group) => group.length);
});
const menuModel = computed(() =>
  menuGroups.value.flatMap((group, index) => [
    ...(index ? [{ separator: true }] : []),
    ...group.map((entry) => ({ label: entry.label, glyph: entry.icon, hint: entry.hint, testid: entry.testid, disabled: entry.disabled, command: () => defer(entry, menuAnchor) })),
  ]),
);

function openMenu(event: Event) {
  if (event.currentTarget instanceof HTMLElement) menuAnchor = event.currentTarget;
  if (phone.value) {
    menuAnchor?.focus({ preventScroll: true });
    sheetOpen.value = true;
  } else menu.value?.toggle(event);
}

watch(
  () => [worktree.value?.path, worktree.value?.branch] as const,
  ([path, branch]) => {
    if (path && branch) void lookupMr(path, branch);
  },
  { immediate: true },
);
</script>

<template>
  <header v-if="node" ref="header" class="session-header" :data-fit="fit" data-testid="session-header">
    <div v-if="phone" class="phone-bar" data-testid="session-header-bar">
      <PhoneMenuButton class="bar-button" />
      <div class="phone-identity">
        <span class="title" data-testid="session-header-title">{{ node.name }}</span>
        <RemoteConnectionStatus />
      </div>
      <span v-if="status" v-tooltip="statusLabel" class="pill" :data-tone="tone" :aria-label="statusLabel" data-testid="session-header-status">
        <StatusIcon class="icon-status" :status="status" :unseen="state?.unseen ?? node.unseen" />
        <span class="pill-label">{{ statusLabel }}</span>
      </span>
      <span class="activity-slot" :data-activity-panel="encodeURIComponent(panel.id)" />
      <VButton ref="phoneMore" class="bar-button" text severity="secondary" :aria-label="t('agents.session.actions')" aria-haspopup="dialog" :aria-expanded="sheetOpen" data-testid="session-header-menu" @pointerdown.prevent @click="openMenu">
        <template #icon><Ellipsis :size="20" /></template>
      </VButton>
    </div>
    <div v-else class="identity">
      <div class="title-row">
        <span ref="titleEl" v-tooltip="node.name" class="title vr-truncate" data-testid="session-header-title">{{ node.name }}</span>
        <span v-if="status" v-tooltip="statusText" class="status" :data-tone="tone" data-testid="session-header-status">
          <StatusDot :status="status" :unseen="state?.unseen ?? node.unseen" />
          <span v-if="!last" class="status-text">{{ statusText }}</span>
        </span>
        <span v-if="share?.shared" v-tooltip="t('remote.share.openShared')" class="shared" data-testid="session-header-shared">{{ t('remote.share.shared') }}</span>
        <ContextMeter v-if="context" :fill="context" :bar="fit < FIT_METER_PERCENT" />
        <OverlapChip v-if="agent && !inspectorShown" v-show="!last" ref="overlap" :agent-id="agent.id" :compact="fit >= FIT_OVERLAP_SHORT" />
        <DefinitionChip v-if="definition.shown.value" v-show="!last" :mark="definition.shown.value" :compact="fit >= FIT_VIEWS_ICONS" />
      </div>
      <div v-if="agent || meta" class="meta" data-testid="session-header-meta">
        <span v-if="agent" v-tooltip="KIND_LABEL[agent.kind]" class="kind" data-testid="session-header-harness"><HarnessIcon :harness="agent.acp_provider ?? agent.kind" /></span>
        <span v-if="meta" class="meta-text vr-truncate">{{ meta }}</span>
      </div>
    </div>
    <SessionViewSwitch v-if="!phone" :panel="panel" :active="active" minimal />
    <SessionViewSwitch v-else-if="isDesktop && !sheetOpen" :panel="panel" :active="active" chord-only />
    <ContinueAsAgentButton v-if="terminalId && lapsed" v-show="phone && !last" ref="continueAs" :terminal="terminalId" :terminal-key="panel.id" :conversation="lapsed" />
    <GitStepButton v-if="phone && worktree && worktree.branch" ref="gitStep" :path="worktree.path" :branch="worktree.branch" :has-request="!!mr" :refresh-key="status" quiet />
    <VIconButton v-if="!phone" v-show="menuModel.length" ref="more" class="more vr-compact-icon" :label="t('agents.session.actions')" aria-haspopup="menu" data-testid="session-header-menu" @click="openMenu">
      <template #icon><Ellipsis :size="16" /></template>
    </VIconButton>
    <BackendSwitchButton v-if="agent" ref="backend" :agent-id="agent.id" @switched="showConfirmedBackend(panel.id, $event)" />
    <ProfileRouteButton v-if="agent && isChat(agent) && !agent.work_item && !agent.ended_at && !agent.archived" ref="route" :agent-id="agent.id" :current-profile="agent.acp_provider ?? agent.kind" :error="agent.provider_error ?? null" :repo-path="worktree ? entities?.projects.get(worktree.project_id)?.repo_path ?? null : null" :can-switch="agent.status !== 'running' && agent.status !== 'needs_feedback'" />
    <RouteButton v-else-if="agent && (!isChat(agent) || agent.work_item)" ref="route" :agent-id="agent.id" :kind="agent.kind" :model="agent.model" :resumable="!!agent.session_id" :error="agent.provider_error ?? null" />
    <CheckpointsButton v-if="agent && !inspectorShown" ref="checkpoints" :agent-id="agent.id" :name="agent.name" :kind="agent.kind" :refresh-key="status" />
    <AgentLogButton v-if="agent && isChat(agent)" ref="agentLog" :agent-id="agent.id" :anchor="moreAnchor" />
    <ShareButton v-if="agent && isDesktop" ref="share" :agent-id="agent.id" :name="node.name" />
    <TaskNoteButton v-if="worktree && !inspectorShown" ref="taskNote" :worktree-id="worktree.id" :branch="worktree.branch" />
    <PhoneSheet v-if="phone" v-model="sheetOpen" :label="t('agents.session.actions')">
      <SessionViewSwitch :panel="panel" :active="active" @select="sheetOpen = false" />
      <VMenu v-if="menuModel.length" :popup="false" :model="menuModel" :label="t('agents.session.actions')" />
    </PhoneSheet>
    <VMenu v-else ref="menu" :model="menuModel" :label="t('agents.session.actions')" />
  </header>
</template>

<style scoped>
.activity-slot { display: contents; }
.session-header {
  position: relative;
  display: flex;
  flex: none;
  align-items: center;
  gap: 12px;
  min-height: 56px;
  padding: var(--vr-space-2) 12px var(--vr-space-2) 18px;
  border-bottom: 1px solid var(--vr-color-border);
}

.session-header :deep(.git-step) {
  display: contents;
}

.session-header :deep(.git-step > .run) {
  display: none;
}

:root:not([data-vr-viewport='phone']) .session-header :deep(.git-step > .form) {
  top: 100%;
}

:root[data-vr-viewport='phone'] .session-header {
  container: session-header / inline-size;
  flex-wrap: wrap;
  gap: var(--vr-space-1);
  min-height: 0;
  padding: 6px var(--vr-space-4);
  border-bottom: 0;
}

:root[data-vr-viewport='phone'] .session-header :deep(.git-step > .error) {
  position: static;
  flex-basis: 100%;
  max-width: none;
  white-space: normal;
}

:root[data-vr-viewport='phone'] .session-header :deep(.continue) {
  display: none;
}

.session-header :deep(.continue),
.session-header .more {
  flex: none;
}

.phone-bar {
  display: flex;
  flex: 1 1 100%;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  min-height: var(--vr-size-touch);
}

.phone-identity {
  display: grid;
  margin-inline-start: auto;
  min-width: 0;
}

.phone-bar .title {
  white-space: nowrap;
  text-overflow: ellipsis;
  overflow: hidden;
  font: 600 max(16px, 1.05rem)/1.3 system-ui, sans-serif;
}
.phone-bar .pill { padding-inline: 0; background: none; }
.phone-bar .pill-label { position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset(50%); }
.phone-bar .bar-button {
  flex: none;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  padding: 0;
  border-radius: 50%;
  color: var(--vr-color-text);
  background: var(--vr-phone-control);
  box-shadow: var(--vr-phone-shadow);
}
.phone-bar .bar-button:last-child { margin-inline-start: auto; }
.phone-bar .icon-status {
  width: 14px;
  height: 14px;
}

.identity {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-width: 12rem;
}

.session-header[data-fit='4'] .identity {
  min-width: 7rem;
}

.title-row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  overflow: hidden;
}

.title {
  flex: 0 1 auto;
  min-width: 4rem;
  font-size: var(--vr-font-size-title);
  font-weight: 600;
}

.pill {
  display: flex;
  flex: none;
  align-items: center;
  max-width: 14rem;
  gap: 5px;
  height: 22px;
  padding: 0 8px;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  white-space: nowrap;
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-full);
}

.status {
  display: inline-flex;
  flex: none;
  align-items: center;
  max-width: 14rem;
  gap: 5px;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  white-space: nowrap;
}

.status :deep(svg) {
  width: 10px;
  height: 10px;
}

.status-text {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.shared {
  flex: none;
  color: var(--vr-color-accent);
  font-size: var(--vr-font-size-xs);
  white-space: nowrap;
}

.pill[data-tone='running'] {
  color: var(--vr-status-running);
  background: var(--vr-tint-running);
}

.pill[data-tone='feedback'] {
  color: var(--vr-status-feedback);
  background: var(--vr-tint-feedback);
}

.pill[data-tone='limit'] {
  color: var(--vr-status-limit);
  background: var(--vr-tint-limit);
}

.pill[data-tone='unseen'] {
  color: var(--vr-status-unseen);
  background: var(--vr-tint-unseen);
}

.pill[data-tone='crashed'] {
  color: var(--vr-status-crashed);
  background: var(--vr-tint-crashed);
}

.status[data-tone='running'] {
  color: var(--vr-status-running);
}

.status[data-tone='feedback'] {
  color: var(--vr-status-feedback);
}

.status[data-tone='limit'] {
  color: var(--vr-status-limit);
}

.status[data-tone='unseen'] {
  color: var(--vr-status-unseen);
}

.status[data-tone='crashed'] {
  color: var(--vr-status-crashed);
}

.meta {
  display: flex;
  align-items: center;
  gap: 6px;
  min-width: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}

.kind {
  display: inline-flex;
  flex: none;
}

</style>
