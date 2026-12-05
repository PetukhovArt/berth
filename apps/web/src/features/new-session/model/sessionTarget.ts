import { computed, onScopeDispose, shallowRef, watch, type ComputedRef, type ShallowRef } from 'vue';
import DAEMON_DEFAULTS from '../../../../../../crates/berth-core/daemon-defaults.json';
import { t } from '../../../shared/lib/i18n/i18n';
import { worktreeBasePrefetch, worktreeBaseSource } from '../../../shared/api/connectors/api';
import { showBaseNotice } from './baseNotice';
import { useWorkspaceWorktreeEntries, type WorkspaceWorktreeEntries } from './workspaceWorktree';
import { useSettings } from '../../../shared/config/settings/store';
import { acknowledged, call, describeError, loadProjectSetup, saveProjectSetup, BerthCallError, useBerth, worktreesOfProject, type Branch, type Worktree } from '../../../entities/session';

export type BranchMode = 'current' | 'existing' | 'new';
type TargetPlan = { kind: 'use'; worktree: Worktree } | { kind: 'create'; branch: string; base: string | null; fetch: boolean } | { kind: 'incomplete'; reason: string };
type Option = { id: string; label: string };

export type SessionTarget = {
  project: ShallowRef<string | null>;
  target: ShallowRef<string | null>;
  mode: ShallowRef<BranchMode>;
  existing: ShallowRef<string | null>;
  fresh: ShallowRef<string>;
  setup: ShallowRef<string>;
  base: ComputedRef<string | null>;
  baseOptions: ComputedRef<Option[]>;
  baseChoice: ShallowRef<string | null>;
  branches: ShallowRef<Branch[] | null>;
  branchesError: ShallowRef<string | null>;
  loading: ShallowRef<boolean>;
  count: ShallowRef<number>;
  sharesBranch: ComputedRef<boolean>;
  projects: ComputedRef<Option[]>;
  targets: ComputedRef<Option[]>;
  creating: ComputedRef<boolean>;
  plan: ComputedRef<TargetPlan>;
  takenNames: ComputedRef<ReadonlySet<string>>;
  entries: WorkspaceWorktreeEntries;
  resolve: (suffixes: string[]) => Promise<string[]>;
};

async function listBranches(project: string): Promise<Branch[]> {
  const reply = await call({ ListBranches: { project } });
  if (!('Branches' in reply)) throw new BerthCallError(t('agents.errors.expectedBranches', { reply: Object.keys(reply).join('') }));
  return reply.Branches.branches;
}

const isDetached = (branch: string) => branch.startsWith('detached');

const NEW_WORKTREE = ':new-worktree';
const DEFAULT_BASES = DAEMON_DEFAULTS.worktree_default_bases;

export function useSessionTarget(initialWorktree: string | null): SessionTarget {
  const berth = useBerth();
  const { values } = useSettings();
  const entities = () => berth?.entities.value;
  const initial = initialWorktree ? entities()?.worktrees.get(initialWorktree) : undefined;

  const project = shallowRef<string | null>(initial?.project_id ?? null);
  const target = shallowRef<string | null>(initial?.id ?? null);
  const mode = shallowRef<BranchMode>('current');
  const existing = shallowRef<string | null>(null);
  const fresh = shallowRef('');
  const setup = shallowRef('');
  const savedSetup = shallowRef('');
  const branches = shallowRef<Branch[] | null>(null);
  const branchesError = shallowRef<string | null>(null);
  const loading = shallowRef(false);
  const count = shallowRef(1);
  const entries = useWorkspaceWorktreeEntries(project);

  const projects = computed<Option[]>(() =>
    (berth?.tree.value ?? []).flatMap((workspace) => workspace.projects.map((candidate) => ({ id: candidate.id, label: candidate.name }))),
  );

  const worktrees = computed(() => {
    const all = entities();
    return all && project.value ? worktreesOfProject(all, project.value) : [];
  });

  const targets = computed<Option[]>(() => {
    const listed = worktrees.value.map((worktree) => ({ id: worktree.id, label: worktree.is_main ? t('agents.worktree.main', { branch: worktree.branch }) : worktree.branch }));
    return listed.length ? [...listed, { id: NEW_WORKTREE, label: t('agents.newSession.newWorktree') }] : listed;
  });

  const creating = computed(() => target.value === NEW_WORKTREE);
  const branchMode = computed<BranchMode>(() => (creating.value ? 'new' : mode.value));
  const mainWorktree = computed(() => worktrees.value.find((worktree) => worktree.is_main) ?? worktrees.value[0]);
  const configuredBase = computed(() => {
    const row = project.value ? entities()?.projects.get(project.value) : undefined;
    if (!row) return null;
    const bases = values.value['sessions.worktreeBase'];
    const folder = row.repo_path.split(/[\\/]/).filter(Boolean).at(-1) ?? '';
    const configured = (bases[row.name] ?? bases[folder] ?? '').trim();
    if (configured) return configured;
    const names = new Set(branches.value?.map((branch) => branch.name));
    return DEFAULT_BASES.find((name) => names.has(name)) ?? null;
  });
  const targetWorktree = computed(() => (creating.value ? mainWorktree.value : worktrees.value.find((worktree) => worktree.id === target.value)));
  const baseChoice = shallowRef<string | null>(null);
  const base = computed(() => {
    const chosen = baseChoice.value ?? configuredBase.value;
    if (chosen) return chosen;
    const main = mainWorktree.value?.branch;
    return main && !isDetached(main) ? main : null;
  });
  const baseOptions = computed<Option[]>(() => {
    const names = (branches.value ?? []).map((branch) => branch.name);
    const current = base.value;
    return (current && !names.includes(current) ? [current, ...names] : names).map((name) => ({ id: name, label: name }));
  });

  let loadSeq = 0;
  async function load(id: string) {
    const seq = ++loadSeq;
    loading.value = true;
    branches.value = null;
    branchesError.value = null;
    try {
      const listed = await listBranches(id);
      if (seq === loadSeq) branches.value = listed;
    } catch (error) {
      if (seq === loadSeq) branchesError.value = describeError(error);
    } finally {
      if (seq === loadSeq) loading.value = false;
    }
  }

  watch(
    project,
    (id, previous) => {
      if (previous !== undefined) {
        target.value = mainWorktree.value?.id ?? null;
        existing.value = null;
        baseChoice.value = null;
      }
      if (id) void load(id);
      setup.value = '';
      savedSetup.value = '';
      if (id) {
        void loadProjectSetup(id)
          .then((command) => {
            if (project.value !== id) return;
            setup.value = command;
            savedSetup.value = command;
          })
          .catch(() => undefined);
      }
    },
    { immediate: true },
  );

  if (!project.value) project.value = projects.value[0]?.id ?? null;

  watch(worktrees, (list) => {
    if (!list.length) target.value = null;
    else if (!creating.value && !list.some((worktree) => worktree.id === target.value)) target.value = mainWorktree.value?.id ?? null;
  }, { immediate: true });

  function planFor(name: string): TargetPlan {
    const all = entities();
    const known = branches.value?.find((branch) => branch.name === name);
    const holder = known?.worktree ? all?.worktrees.get(known.worktree) : worktrees.value.find((worktree) => worktree.branch === name);
    if (holder) return { kind: 'use', worktree: holder };
    const chosenBase = baseChoice.value ?? configuredBase.value;
    if (creating.value && !known && chosenBase) return { kind: 'create', branch: name, base: chosenBase, fetch: baseChoice.value === null };
    const base = branchMode.value === 'new' && !known && targetWorktree.value && !isDetached(targetWorktree.value.branch) ? targetWorktree.value.branch : null;
    return { kind: 'create', branch: name, base, fetch: false };
  }

  const plan = computed<TargetPlan>(() => {
    if (!targetWorktree.value) return { kind: 'incomplete', reason: t('agents.newSession.noTarget') };
    if (branchMode.value === 'current') return { kind: 'use', worktree: targetWorktree.value };
    if (branchMode.value === 'existing') return existing.value ? planFor(existing.value) : { kind: 'incomplete', reason: t('agents.newSession.pickBranch') };
    const name = fresh.value.trim();
    if (/\s/.test(name)) return { kind: 'incomplete', reason: t('agents.newSession.badBranch') };
    return planFor(name);
  });

  const takenNames = computed<ReadonlySet<string>>(() => {
    const current = plan.value;
    const all = entities();
    if (current.kind !== 'use' || !all) return new Set();
    const id = current.worktree.id;
    return new Set([
      ...[...all.agents.values()].filter((agent) => agent.worktree_id === id && !agent.archived).map((agent) => agent.name),
      ...[...all.terminals.values()].filter((terminal) => terminal.worktree_id === id).map((terminal) => terminal.name),
    ]);
  });

  const prefetchTarget = computed(() => {
    const current = plan.value;
    const row = project.value ? entities()?.projects.get(project.value) : undefined;
    return current.kind === 'create' && current.fetch && current.base && row ? { repo: row.repo_path, branch: current.base } : null;
  });

  let prefetchTimer: ReturnType<typeof setTimeout> | undefined;
  watch(
    () => JSON.stringify(prefetchTarget.value),
    () => {
      clearTimeout(prefetchTimer);
      const target = prefetchTarget.value;
      if (!target) return;
      prefetchTimer = setTimeout(() => worktreeBasePrefetch(target.repo, target.branch).catch(() => undefined), 150);
    },
    { immediate: true },
  );
  onScopeDispose(() => clearTimeout(prefetchTimer));

  async function fetchBase(id: string, branch: string): Promise<string> {
    const row = entities()?.projects.get(id);
    if (!row) throw new BerthCallError(t('agents.newSession.noTarget'));
    const chosen = await worktreeBaseSource(row.repo_path, branch);
    if (chosen.base && chosen.local_copy) showBaseNotice(t('agents.newSession.baseFromLocalCopy', { branch, copy: chosen.local_copy, detail: chosen.detail ?? '' }));
    if (chosen.base) return chosen.base;
    throw new BerthCallError(t('agents.newSession.baseFetchFailed', { branch, detail: chosen.detail ?? '' }));
  }

  const sharesBranch = computed(() => {
    const current = plan.value;
    return current.kind === 'create' && (branches.value?.some((branch) => branch.name === current.branch) ?? false);
  });

  async function saveSetup(id: string) {
    const command = setup.value.trim();
    if (command === savedSetup.value) return;
    await saveProjectSetup(id, command);
    savedSetup.value = command;
  }

  async function openWorkspaceWorktree(branch: string, suffixes: string[]): Promise<string[]> {
    const id = project.value;
    if (!id) throw new BerthCallError(t('agents.newSession.noTarget'));
    await saveSetup(id);
    const opened = await entries.open(branch);
    if (opened.warnings.length) showBaseNotice(t('agents.newSession.workspaceWorktreeWarnings', { warnings: opened.warnings.join('; ') }));
    return suffixes.map(() => opened.worktree);
  }

  async function resolve(suffixes: string[]): Promise<string[]> {
    const current = plan.value;
    if (current.kind === 'incomplete') throw new BerthCallError(current.reason);
    if (creating.value && entries.active.value) return openWorkspaceWorktree(current.kind === 'use' ? current.worktree.branch : current.branch, suffixes);
    if (current.kind === 'use') return suffixes.map(() => current.worktree.id);
    const id = project.value;
    if (!id) throw new BerthCallError(t('agents.newSession.noTarget'));
    const base = current.fetch && current.base ? await fetchBase(id, current.base) : current.base;
    await saveSetup(id);
    const made = new Map<string, string>();
    const ids: string[] = [];
    for (const suffix of suffixes) {
      const branch = suffix && current.branch && !sharesBranch.value ? `${current.branch}-${suffix}` : current.branch;
      const key = branch || suffix;
      let worktree = made.get(key);
      if (!worktree) {
        const created = await acknowledged({ CreateWorktree: { project: id, branch, base } });
        if (!created || !('Worktree' in created)) throw new BerthCallError(t('agents.errors.noWorktreeCreated'));
        worktree = created.Worktree;
        made.set(key, worktree);
      }
      ids.push(worktree);
    }
    return ids;
  }

  return { project, target, mode, existing, fresh, setup, base, baseOptions, baseChoice, branches, branchesError, loading, count, projects, targets, creating, plan, takenNames, sharesBranch, entries, resolve };
}
