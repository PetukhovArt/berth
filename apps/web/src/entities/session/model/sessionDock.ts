import { computed, effectScope, shallowRef, watch } from 'vue';
import type { DockviewApi } from 'dockview-vue';
import { splitPosition, titleKey, useDock, type PanelPosition, type PanelSpec } from '../../../shared/model/dock';
import { FILE_PANEL_PREFIX, HTML_PANEL_PREFIX, berthViewable, fileNameOf, filePanelId, filePanelPath, htmlPanelId, isFilePanel, isHtmlPanel, isMarkdownPanel, normalizePath } from '../../../shared/lib/markdownFiles';
import { t } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { useIsPhone } from '../../../shared/ui/kit';
import { layoutIds, layoutText, normalizeLayout, singleStack, type Layout } from '../../../shared/model/layout';
import { layoutLoaded, onLayoutText, saveLayout, savedLayout, startLayout } from '../../../shared/model/layoutFile';
import { externalKey, externalOfKey, externalTarget, isExternalPanel, useExternalSessions, type ExternalSession } from './external';
import { reviveChannel } from './channels';
import { reviveLocalChannel } from './localChannels';
import { isChat, markSeen, onAgentSpawned, sessionKey, useBerth, type SessionNode, type SessionRef, type WorktreeNode } from './berth';
import { loadOpenTabs, saveOpenTabs } from './openTabs';
import { sessionPaths } from '../lib/sessionPaths';

export const METRICS_PANEL = 'metrics';
const SAVE_DELAY = 400;
const isSessionPanel = (id: string) => id.startsWith('agent:') || id.startsWith('terminal:');

function filePanel(path: string, hash = ''): PanelSpec {
  return { id: filePanelId(path), component: 'markdown', title: fileNameOf(path), params: { path: normalizePath(path), hash }, renderer: 'always' };
}

function htmlPanel(path: string): PanelSpec {
  return { id: htmlPanelId(path), component: 'html', title: fileNameOf(path), params: { path: normalizePath(path) }, renderer: 'always' };
}

const isLooking = () => document.visibilityState === 'visible' && document.hasFocus();

function reviveFile(id: string): PanelSpec | undefined {
  if (isHtmlPanel(id)) return htmlPanel(id.slice(HTML_PANEL_PREFIX.length));
  if (isMarkdownPanel(id)) return filePanel(id.slice(FILE_PANEL_PREFIX.length));
  return undefined;
}

function createSessionDock() {
  const berth = useBerth();
  const dock = useDock();
  const { activeKey, visible, withDock, openPanel } = dock;
  const openingKey = shallowRef<string | null>(null);
  const createdInput = shallowRef<string | null>(null);
  const savedHistoryTabs = shallowRef<ReadonlySet<string>>(new Set());
  let openingBeside: string | undefined;
  let openingReplace = false;
  const openTabs = loadOpenTabs();
  const mobile = useIsPhone();
  let restoring = true;
  let partial = false;
  let saveTimer: ReturnType<typeof setTimeout> | undefined;
  startLayout();

  const openSessionKeys = computed(() => {
    const aliases = useExternalSessions()?.terminalOf.value;
    const keys = new Set<string>();
    const openHistory = new Set<string>();
    for (const id of dock.openPanelIds.value) {
      if (isSessionPanel(id) || isExternalPanel(id)) keys.add(aliases?.get(id) ?? id);
      if (externalOfKey(id)?.harness === 'antigravity') openHistory.add(id);
    }
    if (openHistory.size) for (const agent of berth?.entities.value.agents.values() ?? []) {
      if (agent.acp_provider === 'antigravity' && agent.session_id && isChat(agent)
        && openHistory.has(externalKey({ harness: 'antigravity', id: agent.session_id }))) {
        keys.add(sessionKey({ Agent: agent.id }));
      }
    }
    return keys;
  });
  const paths = computed(() => sessionPaths(berth?.tree.value ?? []));
  const activePath = computed(() => (activeKey.value ? paths.value.get(activeKey.value) : undefined));
  const activeSession = computed(() => (activeKey.value ? berth?.sessions.value.get(activeKey.value) : undefined));

  watch(
    () => [...(berth?.sessions.value.values() ?? [])].map((session) => [session.key, session.name] as const),
    (names) => {
      const api = dock.api.value;
      if (!api) return;
      const linked = useExternalSessions()?.linked.value;
      for (const [key, name] of names) {
        const panel = api.getPanel(key);
        if (panel && panel.title !== name) panel.api.setTitle(name);
        const conversation = linked?.get(key);
        const conversationPanel = conversation ? api.getPanel(externalKey(conversation)) : undefined;
        if (conversationPanel && conversationPanel.title !== name) conversationPanel.api.setTitle(name);
      }
    },
  );

  function findWorktree(id: string | null | undefined): WorktreeNode | null {
    if (!id) return null;
    for (const workspace of berth?.tree.value ?? []) for (const project of workspace.projects) for (const worktree of project.worktrees) if (worktree.id === id) return worktree;
    return null;
  }

  function worktreeOfFile(file: string): WorktreeNode | null {
    let best: WorktreeNode | null = null;
    for (const workspace of berth?.tree.value ?? [])
      for (const project of workspace.projects)
        for (const worktree of project.worktrees) {
          const root = normalizePath(worktree.path).replace(/\/+$/, '');
          if (file.startsWith(`${root}/`) && (!best || root.length > best.path.length)) best = worktree;
        }
    return best;
  }

  const activeWorktree = computed(() => {
    const byPath = findWorktree(activePath.value?.worktree.id);
    const key = activeKey.value;
    return byPath || !key || !isFilePanel(key) ? byPath : worktreeOfFile(filePanelPath(key));
  });

  const activeWorktreeId = computed(() => {
    const known = activeWorktree.value?.id;
    const key = activeKey.value;
    if (known || !key || !isExternalPanel(key)) return known ?? null;
    const session = useExternalSessions()?.anyByKey.value.get(key);
    return session ? (externalTarget(session, berth?.entities.value)?.worktreeId ?? null) : null;
  });

  const looking = shallowRef(isLooking());
  const watchLooking = () => (looking.value = isLooking());
  for (const event of ['focus', 'blur']) window.addEventListener(event, watchLooking);
  document.addEventListener('visibilitychange', watchLooking);

  const shownUnseenAgents = computed(() => {
    if (!visible.value || !looking.value || berth?.connection.value.state !== 'connected') return [];
    const terminalOf = useExternalSessions()?.terminalOf.value;
    const agents: string[] = [];
    for (const id of dock.shown.value) {
      const session = berth.sessions.value.get(terminalOf?.get(id) ?? id);
      if (session?.unseen && 'Agent' in session.ref) agents.push(session.ref.Agent);
    }
    return agents;
  });

  watch(shownUnseenAgents, (agents, previous) => {
    for (const agent of agents) if (!previous?.includes(agent)) void markSeen(agent);
  });

  watch(
    () => berth?.sessions.value,
    (sessions) => {
      if (!sessions || berth?.connection.value.state !== 'connected') return;
      const api = dock.api.value;
      if (api) reopen(api);
      if (api) closeGone(api);
      const opening = openingKey.value ? sessions.get(openingKey.value) : undefined;
      if (!opening) return;
      openingKey.value = null;
      openSession(opening, openingBeside, openingReplace);
      openingBeside = undefined;
      openingReplace = false;
    },
  );

  function sessionPosition(session: SessionNode, api: DockviewApi, split: boolean): PanelPosition | undefined {
    if (split) return splitPosition(api);
    const worktree = paths.value.get(session.key)?.worktree.id;
    const sibling = api.panels.find((panel) => panel.id !== session.key && paths.value.get(panel.id)?.worktree.id === worktree);
    return sibling ? { referencePanel: sibling.id, direction: 'within' } : undefined;
  }

  function addSessionPanel(session: SessionNode, api: DockviewApi, split = false) {
    const position = sessionPosition(session, api, split);
    api.addPanel({ id: session.key, component: 'session', title: session.name, params: { session: session.ref }, renderer: 'always', ...(position ? { position } : {}) });
  }

  function openSession(session: SessionNode, beside?: string, replace = false, split = false) {
    withDock((api) => {
      const existing = api.getPanel(session.key);
      const anchor = beside ? api.getPanel(beside) : undefined;
      if (existing) existing.api.setActive();
      else if (anchor) api.addPanel({ id: session.key, component: 'session', title: session.name, params: { session: session.ref }, renderer: 'always', position: { referencePanel: anchor.id, direction: 'within' } });
      else addSessionPanel(session, api, split);
      if (replace) anchor?.api.close();
    });
  }

  function openSpawned(agent: string, spawnedBy: string) {
    const api = dock.api.value;
    const session = berth?.sessions.value.get(sessionKey({ Agent: agent }));
    if (!api || !session || api.getPanel(session.key)) return;
    const parent = sessionKey({ Agent: spawnedBy });
    const terminalOf = useExternalSessions()?.terminalOf.value;
    const anchor = api.panels.find((panel) => (terminalOf?.get(panel.id) ?? panel.id) === parent);
    if (!anchor) return;
    api.addPanel({ id: session.key, component: 'session', title: session.name, params: { session: session.ref }, renderer: 'always', position: { referencePanel: anchor.id, direction: 'within' }, inactive: true });
  }

  onAgentSpawned(openSpawned);

  function openLinkedConversation(session: SessionNode, linked: Pick<ExternalSession, 'harness' | 'id'>) {
    withDock((api) => {
      const id = externalKey(linked);
      const existing = api.getPanel(id);
      if (existing) {
        existing.api.setActive();
        return;
      }
      if (!api.getPanel(session.key)) addSessionPanel(session, api);
      api.addPanel({ id, component: 'conversation', title: session.name, params: { harness: linked.harness, id: linked.id }, position: { referencePanel: session.key, direction: 'within' } });
    });
  }

  function openFile(path: string, options: { hash?: string; worktreeId?: string; from?: string } = {}) {
    withDock((api) => {
      const isHtml = berthViewable(path) === 'html';
      const id = isHtml ? htmlPanelId(path) : filePanelId(path);
      const hash = options.hash ?? '';
      const existing = api.getPanel(id);
      if (existing) {
        existing.api.updateParameters(isHtml ? { path: normalizePath(path) } : { path: normalizePath(path), hash });
        existing.api.setActive();
        return;
      }
      const anchor =
        options.from && api.getPanel(options.from)
          ? options.from
          : options.worktreeId
            ? api.panels.find((panel) => paths.value.get(panel.id)?.worktree.id === options.worktreeId)?.id
            : undefined;
      const position: PanelPosition | undefined = anchor ? { referencePanel: anchor, direction: 'within' } : undefined;
      const spec = isHtml ? htmlPanel(path) : filePanel(path, hash);
      api.addPanel({ ...spec, ...(position ? { position } : {}) });
    });
  }

  function openExternal(session: Pick<ExternalSession, 'harness' | 'id' | 'title'>, split = false, beside?: string, readOnly = false) {
    const id = externalKey(session);
    if (readOnly) {
      savedHistoryTabs.value = new Set([...savedHistoryTabs.value, id]);
      dock.api.value?.getPanel(id)?.api.setTitle(session.title);
    }
    const anchor: PanelPosition | boolean = beside && dock.api.value?.getPanel(beside) ? { referencePanel: beside, direction: 'within' } : split;
    openPanel({ id, component: 'conversation', title: session.title, params: { harness: session.harness, id: session.id } }, anchor);
  }

  function openKey(key: string) {
    const node = berth?.sessions.value.get(key);
    if (node) {
      openSession(node);
      return;
    }
    const session = useExternalSessions()?.anyByKey.value.get(key);
    if (session) openExternal(session);
  }

  const metricsPanel = (): PanelSpec => ({ id: METRICS_PANEL, component: 'metrics', title: t('agents.metrics.title'), params: titleKey('agents.metrics.title') });

  function openMetrics() {
    openPanel(metricsPanel());
  }

  function openWhenListed(session: SessionRef, beside?: string, replace = false) {
    const key = sessionKey(session);
    const node = berth?.sessions.value.get(key);
    if (node) openSession(node, beside, replace);
    else {
      openingBeside = beside;
      openingReplace = replace;
      openingKey.value = key;
    }
  }

  function cancelCreatedInput() {
    if (openingKey.value === createdInput.value) openingKey.value = null;
    createdInput.value = null;
  }

  watch(createdInput, (key, _, onCleanup) => {
    if (!key) return;
    const controller = new AbortController();
    const options = { capture: true, signal: controller.signal };
    window.addEventListener('pointerdown', cancelCreatedInput, options);
    window.addEventListener('keydown', (event) => {
      if (event.key === 'Tab' || event.key === 'Escape' || event.ctrlKey || event.metaKey || event.altKey) cancelCreatedInput();
    }, options);
    const stop = watch([activeKey, visible], ([panel, shown]) => {
      if (!shown || panel !== key) cancelCreatedInput();
    }, { flush: 'sync' });
    onCleanup(() => { controller.abort(); stop(); });
  }, { flush: 'sync' });

  function openCreated(session: SessionRef) {
    cancelCreatedInput();
    createdInput.value = sessionKey(session);
    openWhenListed(session);
  }

  function createdInputFocus(panel: string | undefined) {
    if (!panel || panel !== createdInput.value) return;
    return (focus: () => void) => requestAnimationFrame(() => {
      if (panel !== createdInput.value || panel !== activeKey.value || !visible.value) return;
      cancelCreatedInput();
      focus();
    });
  }

  function reviveSession(id: string): PanelSpec | undefined {
    const session = isSessionPanel(id) ? berth?.sessions.value.get(id) : undefined;
    return session ? { id: session.key, component: 'session', title: session.name, params: { session: session.ref }, renderer: 'always' } : undefined;
  }

  function reviveExternal(id: string): PanelSpec | undefined {
    const conversation = externalOfKey(id);
    if (!conversation) return undefined;
    const title = useExternalSessions()?.anyByKey.value.get(id)?.title ?? conversation.id;
    return { id, component: 'conversation', title, params: { harness: conversation.harness, id: conversation.id } };
  }

  const reviveMetrics = (id: string) => (id === METRICS_PANEL ? metricsPanel() : undefined);

  function finishRestore(api: DockviewApi) {
    restoring = false;
    remember(api);
  }

  function reopen(api: DockviewApi) {
    if (!restoring || !layoutLoaded.value) return;
    const layout = savedLayout.value ?? (openTabs ? singleStack(openTabs.keys, openTabs.active) : null);
    if (!layout || !useSettings().values.value['sessions.restoreOnRestart']) {
      finishRestore(api);
      return;
    }
    const sessions = berth?.sessions.value;
    const ready = (!!sessions?.size && berth?.connection.value.state === 'connected') || !layoutIds(layout.dock).some(isSessionPanel);
    if (!ready && partial) return;
    dock.applyLayout(layout);
    partial = true;
    if (ready) finishRestore(api);
  }

  watch(layoutLoaded, (loaded) => {
    const api = dock.api.value;
    if (loaded && api) reopen(api);
  });

  function applyEdited(layout: Layout | null) {
    const api = dock.api.value;
    if (!layout || restoring || mobile.value || !api) return;
    const current = dock.currentLayout(savable);
    if (current && layoutText(normalizeLayout(layout, savable)) === layoutText(current)) return;
    dock.applyLayout(layout);
  }

  onLayoutText(applyEdited);

  watch(mobile, (phone) => {
    const api = dock.api.value;
    if (phone || restoring || !api || !savedLayout.value) return;
    dock.applyLayout(savedLayout.value);
  });

  function closeGone(api: DockviewApi) {
    const sessions = berth?.sessions.value;
    if (!sessions || berth?.connection.value.state !== 'connected') return;
    for (const panel of api.panels) if (isSessionPanel(panel.id) && !sessions.has(panel.id)) panel.api.close();
  }

  const savable = (id: string) => isSessionPanel(id) || dock.revive(id) !== undefined;

  function scheduleSave() {
    if (restoring || mobile.value) return;
    clearTimeout(saveTimer);
    saveTimer = setTimeout(() => {
      if (restoring || mobile.value || dock.isLoading()) return;
      const layout = dock.currentLayout(savable);
      if (layout) saveLayout(layout);
    }, SAVE_DELAY);
  }

  function remember(api: DockviewApi) {
    closeGone(api);
    if (restoring) return;
    const keep = useSettings().values.value['sessions.restoreOnRestart'];
    const keys = api.panels.map((panel) => panel.id).filter(savable);
    saveOpenTabs(keep ? { keys, active: api.activePanel?.id ?? null } : null);
    scheduleSave();
  }

  dock.revivable(reviveFile);
  dock.revivable(reviveSession);
  dock.revivable(reviveExternal);
  dock.revivable(reviveMetrics);
  dock.revivable(reviveChannel);
  dock.revivable(reviveLocalChannel);
  dock.hook({
    keep: (id) => !isSessionPanel(id) || (berth?.sessions.value.has(id) ?? false),
    ready: reopen,
    change: remember,
    layout: scheduleSave,
  });

  return {
    paths,
    openSessionKeys,
    savedHistoryTabs: computed(() => savedHistoryTabs.value),
    activeSession,
    activeWorktree,
    activeWorktreeId,
    worktreeOfFile,
    openSession,
    openKey,
    openWhenListed,
    openCreated,
    createdInputFocus,
    openLinkedConversation,
    openExternal,
    openFile,
    openMetrics,
  };
}

let store: ReturnType<typeof createSessionDock> | null = null;

export function useSessionDock() {
  store ??= effectScope(true).run(createSessionDock) as ReturnType<typeof createSessionDock>;
  return store;
}
