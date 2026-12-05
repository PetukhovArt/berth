import type { CanvasRule, DisabledBy, LocalWebhooks, OrgChange, OrgProject, OrgProposal, OrgWorkspace, RuleCanvas, RuleCanvases, RuleOrg, RuleCheck, RuleProblem, RuleRun, RuleSkip, StepProgress, StepState, TeamCanvas, WaitingVersion, WorkspaceLink } from './types';

type Raw = Record<string, unknown>;

const STATES: readonly StepState[] = ['done', 'skipped', 'waiting', 'failed', 'pending', 'not_reached', 'unknown'];

const record = (value: unknown): Raw | null => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : null);
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const maybeText = (value: unknown): string | null => (typeof value === 'string' ? value : null);
const strings = (value: unknown): string[] => list(value).filter((item): item is string => typeof item === 'string');
const number =(value: unknown): number => (typeof value === 'number' ? value : 0);
const maybeNumber = (value: unknown): number | null => (typeof value === 'number' ? value : null);

function step(value: unknown): StepProgress | null {
  const raw = record(value);
  if (!raw || typeof raw.path !== 'string') return null;
  const state = STATES.find((known) => known === raw.state) ?? 'unknown';
  return { path: raw.path, state };
}

function run(value: unknown): RuleRun | null {
  const raw = record(value);
  if (!raw || typeof raw.id !== 'string') return null;
  const event = record(raw.event);
  return {
    id: raw.id,
    version: text(raw.version),
    status: text(raw.status),
    reason: maybeText(raw.reason),
    workspace: maybeText(raw.workspace),
    created_at: number(raw.created_at),
    updated_at: number(raw.updated_at),
    event: event ? { kind: text(event.kind), at_ms: number(event.at_ms) } : null,
    steps: list(raw.steps).map(step).filter((item): item is StepProgress => item !== null),
  };
}

function skip(value: unknown): RuleSkip | null {
  const raw = record(value);
  return raw && typeof raw.at === 'number' ? { event: text(raw.event), reason: text(raw.reason), at: raw.at } : null;
}

function waiting(value: unknown): WaitingVersion | null {
  const raw = record(value);
  return raw && typeof raw.version === 'string' ? { version: raw.version, agent: text(raw.agent), diff: text(raw.diff), created_at: number(raw.created_at) } : null;
}

function disabledBy(value: unknown): DisabledBy | null {
  const raw = record(value);
  return raw && typeof raw.id === 'string' && typeof raw.name === 'string' ? { id: raw.id, name: raw.name } : null;
}

function rule(value: unknown): CanvasRule | null {
  const raw = record(value);
  if (!raw || typeof raw.id !== 'string' || typeof raw.name !== 'string') return null;
  return {
    id: raw.id,
    name: raw.name,
    scope: text(raw.scope),
    status: text(raw.status),
    version: text(raw.version),
    owner: text(raw.owner),
    ast: raw.ast,
    created_at: number(raw.created_at),
    updated_at: number(raw.updated_at),
    last_run_at: maybeNumber(raw.last_run_at),
    last_skip: skip(raw.last_skip),
    disabled_reason: maybeText(raw.disabled_reason),
    next_run_at: maybeNumber(raw.next_run_at),
    disabled_by: disabledBy(raw.disabled_by),
    yaml: text(raw.yaml),
    runs: list(raw.runs).map(run).filter((item): item is RuleRun => item !== null),
    waiting: waiting(raw.waiting),
  };
}

function org(value: unknown): RuleOrg {
  const raw = record(value) ?? {};
  const workspaces = list(raw.workspaces).flatMap((item): OrgWorkspace[] => {
    const w = record(item);
    return w && typeof w.id === 'string' ? [{ id: w.id, name: text(w.name) || w.id, slug: text(w.slug) }] : [];
  });
  const projects = list(raw.projects).flatMap((item): OrgProject[] => {
    const p = record(item);
    return p && typeof p.id === 'string' ? [{ id: p.id, name: text(p.name) || p.id, workspace: maybeText(p.workspace) }] : [];
  });
  const links = list(raw.links).flatMap((item): WorkspaceLink[] => {
    const l = record(item);
    return l && typeof l.provider === 'string' && typeof l.consumer === 'string' ? [{ provider: l.provider, consumer: l.consumer, read: l.read === true, work: l.work === true }] : [];
  });
  return { workspaces, projects, links };
}

function orgChange(value: unknown): OrgChange | null {
  const raw = record(value);
  const [variant, body] = raw ? (Object.entries(raw)[0] ?? []) : [];
  const b = record(body);
  if (!b) return null;
  switch (variant) {
    case 'SaveWorkspace':
      return typeof b.name === 'string' && typeof b.slug === 'string' ? { SaveWorkspace: { id: maybeText(b.id), name: b.name, slug: b.slug } } : null;
    case 'AssignProject':
      return typeof b.project === 'string' ? { AssignProject: { project: b.project, workspace: maybeText(b.workspace) } } : null;
    case 'Link':
      return typeof b.provider === 'string' && typeof b.consumer === 'string' ? { Link: { provider: b.provider, consumer: b.consumer, read: b.read === true, work: b.work === true } } : null;
    case 'Unlink':
      return typeof b.provider === 'string' && typeof b.consumer === 'string' ? { Unlink: { provider: b.provider, consumer: b.consumer } } : null;
    case 'RemoveWorkspace':
      return typeof b.id === 'string' ? { RemoveWorkspace: { id: b.id } } : null;
    case 'ClaimNamespace':
      return typeof b.namespace === 'string' ? { ClaimNamespace: { namespace: b.namespace } } : null;
    case 'ReleaseNamespace':
      return typeof b.namespace === 'string' ? { ReleaseNamespace: { namespace: b.namespace } } : null;
    default:
      return null;
  }
}

function proposal(value: unknown): OrgProposal | null {
  const raw = record(value);
  if (!raw || typeof raw.id !== 'string') return null;
  const changes = list(raw.changes).map(orgChange).filter((item): item is OrgChange => item !== null);
  return changes.length ? { id: raw.id, author: text(raw.author), created_at: number(raw.created_at), changes } : null;
}

function canvas(value: unknown): RuleCanvas | null {
  const raw = record(value);
  if (!raw) return null;
  return {
    org: org(raw.org),
    rules: list(raw.rules).map(rule).filter((item): item is CanvasRule => item !== null),
    proposals: list(raw.proposals).map(proposal).filter((item): item is OrgProposal => item !== null),
  };
}

function team(value: unknown): TeamCanvas | null {
  const raw = record(value);
  if (!raw) return null;
  return { url: text(raw.url), canvas: canvas(raw.canvas), error: maybeText(raw.error) };
}

export function parseRun(json: string): RuleRun | null {
  try {
    return run(JSON.parse(json));
  } catch {
    return null;
  }
}

function problem(value: unknown): RuleProblem | null {
  const raw = record(value);
  return raw && typeof raw.node === 'string' && typeof raw.message === 'string' ? { node: raw.node, field: text(raw.field), message: raw.message } : null;
}

export function parseCheck(json: string): RuleCheck | null {
  try {
    const raw = record(JSON.parse(json));
    if (!raw || !Array.isArray(raw.problems)) return null;
    return { problems: raw.problems.map(problem).filter((item): item is RuleProblem => item !== null), yaml: text(raw.yaml), version: text(raw.version) };
  } catch {
    return null;
  }
}

function webhooks(value: unknown): LocalWebhooks | null {
  const raw = record(value);
  return raw && typeof raw.port === 'number' ? { enabled: raw.enabled === true, port: raw.port, expose: raw.expose === true } : null;
}

export function parseCanvases(json: string): RuleCanvases | null {
  const raw = record(JSON.parse(json));
  if (!raw || !('personal' in raw)) return null;
  const local = record(raw.local);
  return { personal: canvas(raw.personal), team: team(raw.team), hubProjects: strings(local?.hub_projects), eventKinds: strings(local?.event_kinds), webhooks: webhooks(local?.webhooks) };
}
