import { computed, shallowRef, watch, type ComputedRef, type ShallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { BerthCallError, call, useBerth } from '../../../entities/session';

export type EntryMode = 'off' | 'read' | 'write';
type Candidate = { id: string; label: string };
type Opened = { worktree: string; warnings: string[] };

export type WorkspaceWorktreeEntries = {
  candidates: ComputedRef<Candidate[]>;
  modes: ShallowRef<Readonly<Record<string, EntryMode>>>;
  write: ComputedRef<Candidate[]>;
  read: ComputedRef<Candidate[]>;
  active: ComputedRef<boolean>;
  set: (project: string, mode: EntryMode) => void;
  open: (branch: string) => Promise<Opened>;
};

function parseOpened(json: string): Opened {
  const raw: unknown = JSON.parse(json);
  const record = typeof raw === 'object' && raw !== null ? (raw as Record<string, unknown>) : {};
  const worktree = record.worktree;
  if (typeof worktree !== 'string' || !worktree) throw new BerthCallError(t('agents.errors.noWorktreeCreated'));
  const warnings = Array.isArray(record.warnings) ? record.warnings.filter((warning): warning is string => typeof warning === 'string') : [];
  return { worktree, warnings };
}

export function useWorkspaceWorktreeEntries(project: ShallowRef<string | null>): WorkspaceWorktreeEntries {
  const berth = useBerth();
  const modes = shallowRef<Readonly<Record<string, EntryMode>>>({});

  const candidates = computed<Candidate[]>(() => {
    const all = berth?.entities.value;
    const primary = project.value ? all?.projects.get(project.value) : undefined;
    if (!all || !primary) return [];
    return [...all.projects.values()]
      .filter((row) => row.workspace_id === primary.workspace_id && row.id !== primary.id)
      .sort((a, b) => a.sort_order - b.sort_order)
      .map((row) => ({ id: row.id, label: row.name }));
  });

  watch(project, () => {
    modes.value = {};
  });

  const withMode = (mode: EntryMode) => candidates.value.filter((candidate) => modes.value[candidate.id] === mode);
  const write = computed(() => withMode('write'));
  const read = computed(() => withMode('read'));
  const active = computed(() => write.value.length + read.value.length > 0);

  function set(id: string, mode: EntryMode) {
    modes.value = { ...modes.value, [id]: mode };
  }

  async function open(branch: string): Promise<Opened> {
    const primary = project.value;
    if (!primary) throw new BerthCallError(t('agents.newSession.noTarget'));
    const reply = await call({ OpenWorkspaceWorktree: { branch, write: [primary, ...write.value.map((entry) => entry.id)], read: read.value.map((entry) => entry.id) } });
    if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
    return parseOpened(reply.Hub.json);
  }

  return { candidates, modes, write, read, active, set, open };
}
