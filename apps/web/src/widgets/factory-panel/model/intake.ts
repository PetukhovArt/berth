import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue';
import { hasBackend, invoke } from '../../../bridge';
import { parseCanvases, type CanvasRule } from '../../../entities/rule';
import { call, describeError, onRulesChanged, useBerth } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import type { Blueprint } from './blueprint';

type Role = { state: string; role: string; exits?: { to?: string; rounds?: number; when?: { in?: string[] } }[] };
type Coordinator = { project: string; harness?: string; model?: string; effort?: string; base?: string; follow_roles?: { roles: Role[] } };
type Source = { workspace: string; tracker: string; forge?: string; revision: string };
type IntakeAst = {
  trigger?: { on?: string; source?: { blueprint?: Source } };
  reaction?: { steps?: { run_agent?: Coordinator }[] };
};
type Intake = { rule: CanvasRule; source: Source; coordinator: Coordinator };
type Mirror = { labels?: boolean; comments?: boolean };
type TrackerRef = { kind: 'github' | 'gitlab' | 'jira'; project: string; host?: string };
type TrackerBindingInfo = {
  label?: string;
  mirror?: Mirror;
  tracker: TrackerRef;
  forges?: TrackerRef[];
};
type WorkspaceBindings = { binding: TrackerBindingInfo | null; projects?: Record<string, TrackerBindingInfo> };

export type DiscoveredBlueprint = {
  path: string;
  name: string;
  profile: string;
  snapshot: boolean;
  revision: string | null;
  blueprint: Blueprint;
};

type FactorySetupInfo = {
  profiles: Record<string, string>;
  blueprints: DiscoveredBlueprint[];
  detectedTrackers: Record<string, string>;
};

export type FactoryProjectConfig = {
  projectVersion: string;
  tracker: string;
  forge: string;
  label: string;
  mirrorLabels: boolean;
  mirrorComments: boolean;
  profile: 'lite' | 'full';
  blueprintPath: string;
  revision?: string;
  blueprint?: Blueprint;
  harness: string;
  model: string;
  effort: string;
  teamReview: boolean;
  base: string;
};

export type FactoryRow = {
  projectVersion: string;
  id: string;
  name: string;
  workspaceId: string;
  workspace: string;
  ownWorkspaceName: string;
  entry: Intake | undefined;
  binding: TrackerBindingInfo | null;
  detectedTracker: string;
  inFactory: boolean;
  profile: 'lite' | 'full';
  enabled: boolean;
  problem: string;
  label: string;
};

type CompiledFactoryProject = {
  trackerBinding: TrackerBindingInfo;
  rules: { name: string }[];
  intakeRuleName: string;
  revision: string;
  blueprintPath: string;
};

function readIntake(rule: CanvasRule): Intake | undefined {
  const ast = rule.ast as IntakeAst | null;
  if (ast?.trigger?.on !== 'tracker.issue_taken') return;
  const source = ast.trigger.source?.blueprint;
  const coordinator = ast.reaction?.steps?.find(step => step.run_agent)?.run_agent;
  if (!source?.workspace || !source.revision || !source.tracker || !coordinator?.project) return;
  return { rule, source, coordinator };
}

function ruleBlueprint(rule: CanvasRule): Source | undefined {
  const ast = rule.ast as IntakeAst | null;
  return ast?.trigger?.source?.blueprint;
}

export function formatTrackerRef(ref: TrackerRef | null | undefined): string {
  if (!ref) return '';
  const { kind, project, host } = ref;
  if (kind === 'github') return `github:${project}`;
  return host ? `${kind}:${host}/${project}` : `${kind}:${project}`;
}

export function formatTrackerSpec(binding: TrackerBindingInfo | null | undefined): string {
  return formatTrackerRef(binding?.tracker);
}

async function hub(request: Parameters<typeof call>[0]) {
  const reply = await call(request);
  if (!('Hub' in reply)) throw new Error(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.Hub.json;
}

async function loadIntakes(projectWorkspaces: string[], repos: Record<string, string>) {
  const canvas = parseCanvases(await hub({ ListRuleCanvas: { workspace: null } }))?.personal;
  if (!canvas) throw new Error(t('factory.control.unavailable'));
  const entries = canvas.rules.flatMap(rule => readIntake(rule) ?? []);
  const pendingRules = canvas.rules.filter(rule => rule.waiting !== null || rule.status === 'pending');
  const legacy = canvas.rules.some(rule => {
    const ast = rule.ast as IntakeAst | null;
    return rule.status === 'live' && ast?.trigger?.on === 'tracker.issue_taken' && !ast.trigger.source?.blueprint;
  });
  const workspaces = [...new Set([...entries.map(entry => entry.source.workspace), ...projectWorkspaces])];
  const bindings = new Map<string, WorkspaceBindings | null>();
  await Promise.all(workspaces.map(async workspace => {
    try {
      const raw = await hub({ Tracker: { workspace, agent: null, call_json: JSON.stringify({ op: 'binding' }) } });
      bindings.set(workspace, JSON.parse(raw) as WorkspaceBindings);
    } catch {
      bindings.set(workspace, null);
    }
  }));
  let setup: FactorySetupInfo = { profiles: {}, blueprints: [], detectedTrackers: {} };
  if (hasBackend) {
    try {
      setup = await invoke<FactorySetupInfo>('factory_setup_read', { repos });
    } catch {
      setup = { profiles: {}, blueprints: [], detectedTrackers: {} };
    }
  }
  return { rules: canvas.rules, entries, pendingRules, bindings, legacy, setup };
}

export function useIntakes() {
  const berth = useBerth();
  const state = shallowRef<Awaited<ReturnType<typeof loadIntakes>>>();
  const error = ref('');
  const busy = ref(false);
  const loading = ref(false);
  let generation = 0;

  const rows = computed(() => {
    const snapshot = state.value;
    const entities = berth?.entities.value;
    if (!entities) return [];
    const projects = [...entities.projects.values()];
    return projects.map(project => {
      const unique = projects.filter(other => other.name === project.name).length === 1;
      const matches = snapshot?.entries.filter(entry => entry.coordinator.project === project.name
        && (unique || entry.source.workspace === project.workspace_id)) ?? [];
      const entry = matches.length === 1 ? matches[0] : undefined;
      const workspaceId = entry?.source.workspace ?? project.workspace_id;
      const workspaceBindings = snapshot?.bindings.get(workspaceId);
      const binding = workspaceBindings?.projects?.[project.name] ?? workspaceBindings?.binding ?? null;
      const ownBindings = snapshot?.bindings.get(project.workspace_id);
      const ownBinding = ownBindings?.projects?.[project.name] ?? ownBindings?.binding ?? null;
      const hasProjectBinding = Boolean(ownBindings?.projects?.[project.name] || workspaceBindings?.projects?.[project.name]);
      const inFactory = matches.length > 0 || hasProjectBinding;
      const enabled = entry?.rule.status === 'live';
      let problem = '';
      if (snapshot) {
        if (matches.length > 1 || snapshot.legacy || (!unique && entry)) problem = t('factory.control.overlap');
        else if (!entry) problem = t('factory.control.missing');
        else if (binding?.tracker.project !== entry.source.tracker) problem = t('factory.control.binding');
        else if (!['live', 'disabled'].includes(entry.rule.status)) problem = t('factory.control.pending');
      }
      const profile = (snapshot?.setup.profiles[project.name] ?? (entry?.coordinator.follow_roles?.roles.some(role => role.state === 'lite_plan') ? 'lite' : 'full')) === 'lite' ? 'lite' as const : 'full' as const;
      return {
        id: project.id,
        projectVersion: JSON.stringify([project.workspace_id, project.name, profile, ownBinding ?? binding]),
        name: project.name,
        workspaceId: project.workspace_id,
        workspace: entities.workspaces.get(workspaceId)?.name ?? workspaceId,
        ownWorkspaceName: entities.workspaces.get(project.workspace_id)?.name ?? project.workspace_id,
        entry,
        binding: ownBinding ?? binding,
        detectedTracker: snapshot?.setup.detectedTrackers[project.id] ?? '',
        inFactory,
        profile,
        enabled,
        problem,
        label: binding ? binding.label ?? 'factory-inbox' : '',
      };
    }).sort((a, b) => Number(!!b.entry?.coordinator.follow_roles) - Number(!!a.entry?.coordinator.follow_roles)
      || Number(!!b.entry) - Number(!!a.entry));
  });

  const loaded = computed(() => state.value !== undefined);
  const blueprints = computed(() => state.value?.setup.blueprints ?? []);
  const pendingRules = computed(() => state.value?.pendingRules ?? []);

  async function refresh() {
    const mine = ++generation;
    loading.value = true;
    try {
      const entities = berth?.entities.value;
      const projects = entities ? [...entities.projects.values()] : [];
      const workspaces = projects.map(project => project.workspace_id);
      const repos = Object.fromEntries(projects.map(project => [project.id, project.repo_path]));
      const next = await loadIntakes(workspaces, repos);
      if (mine !== generation) return;
      state.value = next;
      error.value = '';
    } catch (reason) {
      if (mine === generation) {
        state.value = undefined;
        error.value = describeError(reason);
      }
    } finally {
      if (mine === generation) loading.value = false;
    }
  }

  async function toggle(id: string, enabled: boolean) {
    const previous = rows.value.find(row => row.id === id)?.entry?.rule;
    if (busy.value || !previous) return;
    busy.value = true;
    try {
      await refresh();
      const row = rows.value.find(item => item.id === id);
      if (!row?.entry || row.entry.rule.id !== previous.id || row.entry.rule.version !== previous.version || (enabled && row.problem)) {
        throw new Error(error.value || row?.problem || t('factory.control.changed'));
      }
      await hub({ SetRuleStatus: { hub: 'personal', id: previous.id, enabled } });
      await refresh();
    } catch (reason) {
      error.value = describeError(reason);
    } finally {
      busy.value = false;
    }
  }

  async function approveAllPending() {
    if (busy.value || !pendingRules.value.length) return;
    busy.value = true;
    try {
      for (const rule of pendingRules.value) {
        await hub({ AnswerRuleApproval: { hub: 'personal', rule: rule.id, allow: true } });
      }
      await refresh();
      error.value = '';
    } catch (reason) {
      error.value = describeError(reason);
    } finally {
      busy.value = false;
    }
  }

  async function configureProject(id: string, config: FactoryProjectConfig): Promise<boolean> {
    if (busy.value) return false;
    busy.value = true;
    try {
      await refresh();
      const target = rows.value.find(row => row.id === id);
      const existingSnapshot = state.value;
      if (!target || !existingSnapshot || target.projectVersion !== config.projectVersion
        || target.entry?.source.revision !== config.revision || target.problem === t('factory.control.overlap')) {
        throw new Error(error.value || t('factory.control.changed'));
      }
      const bindings = existingSnapshot.bindings.get(target.workspaceId);
      if (!bindings) throw new Error(t('factory.control.unavailable'));
      const compiled = await invoke<CompiledFactoryProject>('factory_compile_project', {
        input: {
          workspace: target.workspaceId,
          project: target.name,
          tracker: config.tracker.trim(),
          forge: config.forge.trim() || null,
          label: config.label.trim() || null,
          mirrorLabels: config.mirrorLabels,
          mirrorComments: config.mirrorComments,
          profile: config.profile,
          blueprintPath: config.blueprintPath.trim() || null,
          blueprint: config.blueprint,
          harness: config.harness,
          model: config.model.trim() || null,
          effort: config.effort.trim() || null,
          teamReview: config.teamReview,
          base: config.teamReview ? (config.base.trim() || null) : null,
        },
      });
      const previous = bindings.projects?.[target.name] ?? bindings.binding;
      const next = compiled.trackerBinding;
      const sameTracker = previous && formatTrackerSpec(previous) === formatTrackerSpec(next);
      const firstForge = formatTrackerRef(next.forges?.[0]);
      if (!sameTracker || !target.inFactory || formatTrackerRef(previous.forges?.[0]) !== firstForge
        || (previous.label ?? 'factory-inbox') !== (next.label ?? 'factory-inbox')
        || previous.mirror?.labels !== next.mirror?.labels || previous.mirror?.comments !== next.mirror?.comments) {
        const binding = sameTracker ? {
          ...previous,
          label: next.label,
          mirror: next.mirror,
          forges: [...next.forges ?? [], ...(previous.forges ?? []).slice(1).filter(ref => formatTrackerRef(ref) !== firstForge)],
        } : next;
        await hub({
          Tracker: {
            workspace: target.workspaceId,
            agent: null,
            call_json: JSON.stringify({ op: 'bind', project: target.name, binding }),
          },
        });
      }
      let intakeRuleId = '';
      for (const rule of compiled.rules) {
        const raw = await hub({ ApplyRule: { rule_json: JSON.stringify(rule), agent: null } });
        if (rule.name === compiled.intakeRuleName) {
          const parsed = JSON.parse(raw) as { rule?: { id?: string } };
          intakeRuleId = parsed.rule?.id ?? '';
        }
      }
      if (intakeRuleId && !target.enabled) {
        await hub({ SetRuleStatus: { hub: 'personal', id: intakeRuleId, enabled: false } });
      }
      const newNames = new Set(compiled.rules.map(rule => rule.name));
      const stale = existingSnapshot.rules.filter(rule => {
        if (!config.revision || newNames.has(rule.name) || ruleBlueprint(rule)?.revision !== config.revision) return false;
        const on = (rule.ast as IntakeAst).trigger?.on;
        return on === 'tracker.issue_taken' || on === 'forge.review_requested';
      });
      for (const rule of stale) {
        await hub({ DeleteRule: { id: rule.id } });
      }
      await refresh();
      error.value = '';
      return true;
    } catch (reason) {
      error.value = describeError(reason);
      return false;
    } finally {
      busy.value = false;
    }
  }

  async function removeFromFactory(id: string): Promise<boolean> {
    if (busy.value) return false;
    const target = rows.value.find(row => row.id === id);
    if (!target) return false;
    const existingSnapshot = state.value;
    const entities = berth?.entities.value;
    const allProjects = entities ? [...entities.projects.values()] : [];
    const unique = allProjects.filter(other => other.name === target.name).length === 1;
    const matches = existingSnapshot?.entries.filter(entry => entry.coordinator.project === target.name
      && (unique || entry.source.workspace === target.workspaceId)) ?? [];
    const matchSet = new Set(matches);
    const otherScopes = new Set(
      (existingSnapshot?.entries ?? [])
        .filter(entry => !matchSet.has(entry))
        .map(entry => `${entry.source.workspace}|${entry.source.tracker}`),
    );
    const revisions = new Set(matches.map(entry => entry.source.revision));
    const scopes = new Set(matches.map(entry => `${entry.source.workspace}|${entry.source.tracker}`));
    const workspacesToUnbind = new Set<string>();
    if (existingSnapshot?.bindings.get(target.workspaceId)?.projects?.[target.name]) {
      workspacesToUnbind.add(target.workspaceId);
    }
    for (const entry of matches) {
      if (existingSnapshot?.bindings.get(entry.source.workspace)?.projects?.[target.name]) {
        workspacesToUnbind.add(entry.source.workspace);
      }
    }
    busy.value = true;
    try {
      const toDelete = (existingSnapshot?.rules ?? []).filter(rule => {
        const scope = ruleBlueprint(rule);
        if (!scope) return false;
        if (revisions.has(scope.revision)) return true;
        const key = `${scope.workspace}|${scope.tracker}`;
        return scopes.has(key) && !otherScopes.has(key);
      });
      for (const rule of toDelete) {
        await hub({ DeleteRule: { id: rule.id } });
      }
      for (const workspace of workspacesToUnbind) {
        await hub({
          Tracker: {
            workspace,
            agent: null,
            call_json: JSON.stringify({
              op: 'unbind',
              project: target.name,
            }),
          },
        });
      }
      if (hasBackend) {
        await invoke('factory_remove_project', { project: target.name });
      }
      await refresh();
      error.value = '';
      return true;
    } catch (reason) {
      error.value = describeError(reason);
      return false;
    } finally {
      busy.value = false;
    }
  }

  watch(() => berth?.connection.value.state, status => {
    if (status === 'connected') void refresh();
    else {
      generation++;
      state.value = undefined;
      loading.value = false;
      error.value = t('factory.control.unavailable');
    }
  }, { immediate: true });
  const unsubscribe = onRulesChanged(() => { if (!busy.value) void refresh(); });
  onScopeDispose(() => { generation++; unsubscribe(); });
  const overlap = computed(() => !!state.value?.legacy || rows.value.some(row => row.problem === t('factory.control.overlap')));
  return { rows, loaded, blueprints, pendingRules, busy, loading, error, overlap, refresh, toggle, approveAllPending, configureProject, removeFromFactory };
}
