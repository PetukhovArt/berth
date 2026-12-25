import { computed, effectScope, onScopeDispose, shallowRef, watch, type ComputedRef } from 'vue';
import { attentionToasts, useInbox, useInboxSummary } from '../../../features/attention';
import { discoverableViews, hasChanges, lookupChanges, worktreeOf } from '../../../features/session-view-switch';
import { onAcpItem, useBerth, useOpenQuestions, useSessionDock } from '../../../entities/session';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';
import { firstRunActive } from '../../../shared/model/firstRun';
import { useIsPhone } from '../../../shared/ui/kit';

const HINT_IDS = ['worktree', 'permission', 'changes'] as const;
type HintId = (typeof HINT_IDS)[number];

type ActiveHint = {
  id: HintId;
  title: string;
  body: string;
  shortcut: string;
};

type StoredHints = {
  unlocked: HintId[];
  dismissed: HintId[];
};

const STORAGE_KEY = 'berth.contextualHints.v1';
const TOUCH_ONLY_QUERY = '(hover: none) and (pointer: coarse)';
const touchOnly = shallowRef(false);

const isHintId = (value: unknown): value is HintId => typeof value === 'string' && HINT_IDS.some((id) => id === value);

function parseIdList(value: unknown): HintId[] {
  if (!Array.isArray(value)) return [];
  const seen = new Set<HintId>();
  for (const entry of value) {
    if (isHintId(entry)) seen.add(entry);
  }
  return [...seen];
}

function parseStoredHints(raw: string | null): StoredHints {
  if (!raw) return { unlocked: [], dismissed: [] };
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return { unlocked: [], dismissed: [] };
    return {
      unlocked: 'unlocked' in parsed ? parseIdList(parsed.unlocked) : [],
      dismissed: 'dismissed' in parsed ? parseIdList(parsed.dismissed) : [],
    };
  } catch {
    return { unlocked: [], dismissed: [] };
  }
}

function readStoredHints(): StoredHints {
  try {
    return parseStoredHints(localStorage.getItem(STORAGE_KEY));
  } catch {
    return { unlocked: [], dismissed: [] };
  }
}

function writeStoredHints(state: StoredHints): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(state));
  } catch {
    return;
  }
}

const initial = readStoredHints();
const unlocked = shallowRef<readonly HintId[]>(initial.unlocked);
const dismissed = shallowRef<ReadonlySet<HintId>>(new Set(initial.dismissed));
const sawToolDiffPaths = shallowRef<ReadonlySet<string>>(new Set());

function mergeIds(first: Iterable<HintId>, second: Iterable<HintId>): HintId[] {
  const merged = new Set<HintId>(first);
  for (const id of second) merged.add(id);
  return [...merged];
}

function mergeStoredHints(stored: StoredHints, extraUnlocked: readonly HintId[] = unlocked.value, extraDismissed: ReadonlySet<HintId> = dismissed.value): StoredHints {
  const mergedDismissed = new Set(mergeIds(stored.dismissed, mergeIds(extraDismissed, dismissed.value)));
  const mergedUnlocked = mergeIds(stored.unlocked, mergeIds(extraUnlocked, unlocked.value)).filter((id) => !mergedDismissed.has(id));
  return { unlocked: mergedUnlocked, dismissed: [...mergedDismissed] };
}

function applyMergedHints(merged: StoredHints): void {
  const nextDismissed = new Set(merged.dismissed);
  if (nextDismissed.size !== dismissed.value.size || [...nextDismissed].some((id) => !dismissed.value.has(id))) {
    dismissed.value = nextDismissed;
  }
  if (merged.unlocked.length !== unlocked.value.length || merged.unlocked.some((id, index) => unlocked.value[index] !== id)) {
    unlocked.value = merged.unlocked;
  }
}

function persistMerged(nextUnlocked: readonly HintId[], nextDismissed: ReadonlySet<HintId>): void {
  const merged = mergeStoredHints(readStoredHints(), nextUnlocked, nextDismissed);
  applyMergedHints(merged);
  writeStoredHints(merged);
}

function unlockHint(id: HintId): void {
  if (dismissed.value.has(id) || unlocked.value.includes(id)) return;
  persistMerged([...unlocked.value, id], dismissed.value);
}

export function dismissHint(id: HintId): void {
  if (dismissed.value.has(id)) return;
  persistMerged(unlocked.value, new Set(dismissed.value).add(id));
}

function describeHint(id: HintId): ActiveHint {
  const key = (actionId: string) => (touchOnly.value ? '' : shortcutLabel(actionId));
  switch (id) {
    case 'worktree': {
      const shortcut = key('agents.newSession');
      return {
        id,
        title: t('workbench.hints.worktree.title'),
        body: shortcut ? t('workbench.hints.worktree.body', { key: shortcut }) : t('workbench.hints.worktree.bodyNoKey'),
        shortcut,
      };
    }
    case 'permission': {
      const shortcut = key('inbox.nextWaiting');
      return {
        id,
        title: t('workbench.hints.permission.title'),
        body: shortcut ? t('workbench.hints.permission.body', { key: shortcut }) : t('workbench.hints.permission.bodyNoKey'),
        shortcut,
      };
    }
    case 'changes': {
      const shortcut = key('session.view.diff');
      return {
        id,
        title: t('workbench.hints.changes.title'),
        body: shortcut ? t('workbench.hints.changes.body', { key: shortcut }) : t('workbench.hints.changes.bodyNoKey'),
        shortcut,
      };
    }
  }
}

let started = false;
let activeEligibility: ComputedRef<Readonly<Record<HintId, boolean>>> | null = null;

function startHintWatchers(): void {
  if (started) return;
  started = true;
  effectScope(true).run(() => {
    const berth = useBerth();
    const dock = useDock();
    const sessionDock = useSessionDock();
    const openQuestions = useOpenQuestions();
    const inbox = useInbox();
    const inboxSummary = useInboxSummary();
    const phone = useIsPhone();

    const onStorage = (event: StorageEvent) => {
      if (event.key !== STORAGE_KEY && event.key !== null) return;
      const latest = readStoredHints();
      const incoming = event.key === STORAGE_KEY ? parseStoredHints(event.newValue) : { unlocked: [], dismissed: [] };
      const merged = mergeStoredHints(
        latest,
        mergeIds(unlocked.value, incoming.unlocked),
        new Set(mergeIds(dismissed.value, incoming.dismissed)),
      );
      applyMergedHints(merged);
      const latestDismissed = new Set(latest.dismissed);
      const latestUnlocked = latest.unlocked.filter((id) => !latestDismissed.has(id));
      const storedMissing =
        merged.dismissed.some((id) => !latestDismissed.has(id)) ||
        merged.unlocked.some((id) => !latestUnlocked.includes(id));
      if (storedMissing && event.key === STORAGE_KEY) writeStoredHints(merged);
    };
    window.addEventListener('storage', onStorage);
    onScopeDispose(() => window.removeEventListener('storage', onStorage));

    if (typeof window.matchMedia === 'function') {
      const touchMedia = window.matchMedia(TOUCH_ONLY_QUERY);
      const applyTouch = (matches: boolean) => { touchOnly.value = matches; };
      applyTouch(touchMedia.matches);
      const onTouchChange = (event: MediaQueryListEvent) => applyTouch(event.matches);
      touchMedia.addEventListener('change', onTouchChange);
      onScopeDispose(() => touchMedia.removeEventListener('change', onTouchChange));
    }

    onAcpItem((agent, entry) => {
      if (!('Tool' in entry.item) || entry.item.Tool.diff === null) return;
      const entities = berth?.entities.value;
      const worktreeId = entities?.agents.get(agent)?.worktree_id;
      const path = worktreeId ? entities?.worktrees.get(worktreeId)?.path : undefined;
      if (!path) return;
      if (!sawToolDiffPaths.value.has(path)) {
        sawToolDiffPaths.value = new Set(sawToolDiffPaths.value).add(path);
      }
      lookupChanges(path);
    });

    const ready = computed(() => berth?.connection.value.state === 'connected' && !firstRunActive.value);

    const activePanelId = computed(() => {
      if (!ready.value || !dock.visible.value) return null;
      const panelId = dock.activeKey.value;
      return panelId && dock.shown.value.has(panelId) ? panelId : null;
    });

    const activeWorktree = computed(() => {
      const panelId = activePanelId.value;
      return panelId ? worktreeOf(panelId) : null;
    });

    watch(
      () => [activeWorktree.value?.path, sessionDock.activeSession.value?.status] as const,
      ([path]) => {
        if (path) lookupChanges(path);
      },
      { immediate: true },
    );

    const hasProjectSession = computed(() => {
      if (!ready.value || !berth) return false;
      const { projects, worktrees, agents, terminals } = berth.entities.value;
      if (!projects.size) return false;
      const inProject = (worktreeId: string) => {
        const worktree = worktrees.get(worktreeId);
        return worktree !== undefined && projects.has(worktree.project_id);
      };
      for (const agent of agents.values()) {
        if (!agent.archived && !agent.ended_at && !agent.work_item && inProject(agent.worktree_id)) return true;
      }
      for (const terminal of terminals.values()) {
        if (terminal.alive && inProject(terminal.worktree_id)) return true;
      }
      return false;
    });

    const hasPermissionRequest = computed(() => {
      if (!ready.value || !berth || inboxSummary.value.total === 0) return false;
      const hasLivePermission = inbox.items.value.some(
        ({ kind, node }) =>
          kind === 'needs_feedback' &&
          node !== undefined &&
          'Agent' in node.ref &&
          berth.feedback.value.get(node.ref.Agent)?.kind === 'Permission',
      );
      return hasLivePermission || openQuestions.value.some((entry) => entry.request.kind === 'permission');
    });

    const hasFileChange = computed(() => {
      if (!ready.value || !berth) return false;
      if (sawToolDiffPaths.value.size > 0) return true;
      for (const workspace of berth.tree.value) {
        for (const project of workspace.projects) {
          for (const worktree of project.worktrees) {
            if (worktree.sessions.length > 0 && hasChanges(worktree.path)) return true;
          }
        }
      }
      return false;
    });

    const activeDiffEligible = computed(() => {
      const panelId = activePanelId.value;
      if (!panelId) return false;
      if (!discoverableViews(panelId, phone.value).some((mode) => mode.view === 'diff')) return false;
      const worktree = activeWorktree.value;
      return worktree !== null && (hasChanges(worktree.path) || sawToolDiffPaths.value.has(worktree.path));
    });

    activeEligibility = computed<Readonly<Record<HintId, boolean>>>(() => ({
      worktree: hasProjectSession.value,
      permission: hasPermissionRequest.value,
      changes: activeDiffEligible.value,
    }));

    watch(hasProjectSession, (triggered) => { if (triggered) unlockHint('worktree'); }, { immediate: true });
    watch(hasPermissionRequest, (triggered) => { if (triggered) unlockHint('permission'); }, { immediate: true });
    watch(hasFileChange, (triggered) => { if (triggered) unlockHint('changes'); }, { immediate: true });
  });
}

export function useContextualHint() {
  startHintWatchers();
  const phone = useIsPhone();
  return computed<ActiveHint | null>(() => {
    if (firstRunActive.value || phone.value || attentionToasts.value.length > 0) return null;
    const current = activeEligibility?.value;
    if (!current) return null;
    const next = unlocked.value.find((id) => !dismissed.value.has(id) && current[id]);
    return next ? describeHint(next) : null;
  });
}
