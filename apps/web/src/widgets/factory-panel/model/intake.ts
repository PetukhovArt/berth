import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue';
import { parseCanvases, type CanvasRule } from '../../../entities/rule';
import { call, describeError, onRulesChanged, useBerth } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';

type Role = { state: string; role: string; exits?: { to?: string; when?: { in?: string[] } }[] };
type Coordinator = { project: string; harness?: string; model?: string; effort?: string; base?: string; follow_roles?: { roles: Role[] } };
type Source = { workspace: string; tracker: string; revision: string };
type IntakeAst = {
  trigger?: { on?: string; source?: { blueprint?: Source } };
  reaction?: { steps?: { run_agent?: Coordinator }[] };
};
type Intake = { rule: CanvasRule; source: Source; coordinator: Coordinator };
type Binding = { label?: string; tracker: { project: string } };
type WorkspaceBindings = { binding: Binding | null; projects?: Record<string, Binding> };

function readIntake(rule: CanvasRule): Intake | undefined {
  const ast = rule.ast as IntakeAst | null;
  if (ast?.trigger?.on !== 'tracker.issue_taken') return;
  const source = ast.trigger.source?.blueprint;
  const coordinator = ast.reaction?.steps?.find(step => step.run_agent)?.run_agent;
  if (!source?.workspace || !source.revision || !source.tracker || !coordinator?.project) return;
  return { rule, source, coordinator };
}

async function hub(request: Parameters<typeof call>[0]) {
  const reply = await call(request);
  if (!('Hub' in reply)) throw new Error(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.Hub.json;
}

async function loadIntakes() {
  const canvas = parseCanvases(await hub({ ListRuleCanvas: { workspace: null } }))?.personal;
  if (!canvas) throw new Error(t('factory.control.unavailable'));
  const entries = canvas.rules.flatMap(rule => readIntake(rule) ?? []);
  const legacy = canvas.rules.some(rule => {
    const ast = rule.ast as IntakeAst | null;
    return rule.status === 'live' && ast?.trigger?.on === 'tracker.issue_taken' && !ast.trigger.source?.blueprint;
  });
  const bindings = new Map<string, WorkspaceBindings | null>();
  await Promise.all([...new Set(entries.map(entry => entry.source.workspace))].map(async workspace => {
    try {
      const raw = await hub({ Tracker: { workspace, agent: null, call_json: JSON.stringify({ op: 'binding' }) } });
      bindings.set(workspace, JSON.parse(raw) as WorkspaceBindings);
    } catch {
      bindings.set(workspace, null);
    }
  }));
  return { entries, bindings, legacy };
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
      const workspace = entry?.source.workspace ?? project.workspace_id;
      const workspaceBindings = snapshot?.bindings.get(workspace);
      const binding = workspaceBindings?.projects?.[project.name] ?? workspaceBindings?.binding ?? null;
      const enabled = entry?.rule.status === 'live';
      let problem = '';
      if (snapshot) {
        if (matches.length > 1 || snapshot.legacy || (!unique && entry)) problem = t('factory.control.overlap');
        else if (!entry) problem = t('factory.control.missing');
        else if (binding?.tracker.project !== entry.source.tracker) problem = t('factory.control.binding');
        else if (!['live', 'disabled'].includes(entry.rule.status)) problem = t('factory.control.pending');
      }
      return {
        id: project.id, name: project.name, workspace: entities.workspaces.get(workspace)?.name ?? workspace,
        entry, enabled, problem, label: binding ? binding.label ?? 'factory-inbox' : '',
      };
    }).sort((a, b) => Number(!!b.entry?.coordinator.follow_roles) - Number(!!a.entry?.coordinator.follow_roles)
      || Number(!!b.entry) - Number(!!a.entry));
  });

  async function refresh() {
    const mine = ++generation;
    loading.value = true;
    try {
      const next = await loadIntakes();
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
  return { rows, busy, loading, error, overlap, refresh, toggle };
}
