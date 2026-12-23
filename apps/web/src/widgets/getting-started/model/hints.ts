import { computed, effectScope, onScopeDispose, shallowRef, watch, type ComputedRef } from 'vue';
import { attentionToasts } from '../../../features/attention';
import { hasChanges, isAvailable, lookupChanges } from '../../../features/session-view-switch';
import { onAcpItem, useBerth, useOpenQuestions, useSessionDock } from '../../../entities/session';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';
import { firstRunActive } from '../../../shared/model/firstRun';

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

const isHintId = (value: unknown): value is HintId => typeof value === 'string' && HINT_IDS.some((id) => id === value);

function parseIdList(value: unknown): HintId[] {
  if (!Array.isArray(value)) return [];
  const seen = new Set<HintId>();
  for (const entry of value) {
    if (isHintId(entry)) seen.add(entry);
  }
  return [...seen];
}

function readStoredHints(): StoredHints {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (!raw) return { unlocked: [], dismissed: [] };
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
const sawToolDiff = shallowRef(false);

function mergeIds(first: readonly HintId[], second: Iterable<HintId>): HintId[] {
  const merged = new Set<HintId>(first);
  for (const id of second) merged.add(id);
  return [...merged];
}

function applyStoredHints(stored: StoredHints): void {
  const nextDismissed = new Set(stored.dismissed);
  dismissed.value = nextDismissed;
  unlocked.value = stored.unlocked.filter((id) => !nextDismissed.has(id));
}

function persistMerged(nextUnlocked: readonly HintId[], nextDismissed: ReadonlySet<HintId>): void {
  const latest = readStoredHints();
  const mergedDismissed = new Set(mergeIds(latest.dismissed, nextDismissed));
  const mergedUnlocked = mergeIds(latest.unlocked, nextUnlocked).filter((id) => !mergedDismissed.has(id));
  dismissed.value = mergedDismissed;
  unlocked.value = mergedUnlocked;
  writeStoredHints({
    unlocked: mergedUnlocked,
    dismissed: [...mergedDismissed],
  });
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
  switch (id) {
    case 'worktree': {
      const shortcut = shortcutLabel('agents.newSession');
      return {
        id,
        title: t('workbench.hints.worktree.title'),
        body: shortcut ? t('workbench.hints.worktree.body', { key: shortcut }) : t('workbench.hints.worktree.bodyNoKey'),
        shortcut,
      };
    }
    case 'permission': {
      const shortcut = shortcutLabel('inbox.nextWaiting');
      return {
        id,
        title: t('workbench.hints.permission.title'),
        body: shortcut ? t('workbench.hints.permission.body', { key: shortcut }) : t('workbench.hints.permission.bodyNoKey'),
        shortcut,
      };
    }
    case 'changes': {
      const shortcut = shortcutLabel('session.view.diff');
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

    const onStorage = (event: StorageEvent) => {
      if (event.key !== STORAGE_KEY && event.key !== null) return;
      applyStoredHints(readStoredHints());
    };
    window.addEventListener('storage', onStorage);
    onScopeDispose(() => window.removeEventListener('storage', onStorage));

    onAcpItem((_agent, entry) => {
      if ('Tool' in entry.item && entry.item.Tool.diff !== null) sawToolDiff.value = true;
    });

    watch(
      () => [sessionDock.activeWorktree.value?.path, sessionDock.activeSession.value?.status] as const,
      ([path]) => {
        if (path && sessionDock.activeSession.value) lookupChanges(path);
      },
      { immediate: true },
    );

    const ready = computed(() => berth?.connection.value.state === 'connected' && !firstRunActive.value);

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
      if (!ready.value || !berth) return false;
      for (const request of berth.feedback.value.values()) {
        if (request.kind === 'Permission') return true;
      }
      return openQuestions.value.some((entry) => entry.request.kind === 'permission');
    });

    const hasFileChange = computed(() => {
      if (!ready.value || !berth) return false;
      if (sawToolDiff.value) return true;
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
      if (!ready.value || !dock.visible.value) return false;
      const panelId = dock.activeKey.value;
      if (!panelId || !dock.shown.value.has(panelId)) return false;
      return isAvailable(panelId, 'diff');
    });

    activeEligibility = computed<Readonly<Record<HintId, boolean>>>(() => ({
      worktree: hasProjectSession.value,
      permission: hasPermissionRequest.value,
      changes: activeDiffEligible.value && hasFileChange.value,
    }));

    watch(hasProjectSession, (triggered) => { if (triggered) unlockHint('worktree'); }, { immediate: true });
    watch(hasPermissionRequest, (triggered) => { if (triggered) unlockHint('permission'); }, { immediate: true });
    watch(hasFileChange, (triggered) => { if (triggered) unlockHint('changes'); }, { immediate: true });
  });
}

export function useContextualHint() {
  startHintWatchers();
  return computed<ActiveHint | null>(() => {
    if (firstRunActive.value || attentionToasts.value.length > 0) return null;
    const current = activeEligibility?.value;
    if (!current) return null;
    const next = unlocked.value.find((id) => !dismissed.value.has(id) && current[id]);
    return next ? describeHint(next) : null;
  });
}
