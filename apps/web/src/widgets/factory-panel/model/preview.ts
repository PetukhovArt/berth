import { reactive, ref } from 'vue';

export type Step = 'triage' | 'plan' | 'examine' | 'implement' | 'review' | 'cross' | 'env' | 'verify';
export type Failure = 'expired' | 'quota' | 'invalid' | 'timeout' | 'paused' | 'changes';
type Assignment = {
  agent: 'Codex' | 'Claude';
  machine: 'local' | 'remote' | 'cloud';
  effort: 'medium' | 'high';
  tier: 'Pro' | 'Balanced';
  account: 'A' | 'B';
  fallback: 'wait' | 'alternate';
};
type Flow = {
  reviewer: 'session' | 'external';
  profile: 'Lite' | 'Full';
  cross: boolean;
  returns: number;
  target: 'implement' | 'plan';
  assignments: Record<Step, Assignment>;
  positions: Record<string, { x: number; y: number }>;
};
type Attempt = Assignment & { step: Step; number: number; status: 'running' | Failure | 'accepted'; sha: string; receipt?: 'requested' | 'delivered' | 'claimed' | 'verified' };
type Run = { version: number; flow: Flow; history: Attempt[]; done: boolean; stale: boolean; round: number; trigger: string };
type Ticket = { id: string; name: string; needs: string[]; note?: string };
type Sample = { project: string; parent: string; tickets: Ticket[] };
type Project = { enabled: boolean; version: number; live: Flow; draft: Flow; runs: Record<string, Run>; trigger: string; duplicate: boolean; ticket: string; merged: string[] };

export const sample = ref<Sample>();
if (import.meta.env.DEV) {
  const fixtures = import.meta.glob<Sample>('../../../../../../.jig/factory-preview.json', { import: 'default' });
  const load = Object.values(fixtures)[0];
  if (load) void load().then(data => { sample.value = data; });
}

export const previewActive = ref(false);
export const selectedProject = ref('');
const projects = reactive(new Map<string, Project>());

export function defaults(): Flow {
  const role = (tier: Assignment['tier'] = 'Balanced'): Assignment =>
    ({ agent: 'Codex', machine: 'local', effort: 'high', tier, account: 'A', fallback: 'wait' });
  return {
    profile: 'Lite', reviewer: 'session', cross: false, returns: 1, target: 'implement', positions: {},
    assignments: {
      triage: role(), plan: role('Pro'), examine: role(), implement: role('Pro'), review: role(),
      cross: { ...role(), agent: 'Claude', machine: 'cloud', account: 'B' },
      env: { ...role(), effort: 'medium' }, verify: role(),
    },
  };
}

export function copy(flow: Flow): Flow {
  return JSON.parse(JSON.stringify(flow));
}

export function previewProject(id: string): Project {
  if (!projects.has(id)) projects.set(id, { enabled: false, version: 1, live: defaults(), draft: defaults(), runs: {}, trigger: 'factory-inbox', duplicate: false, ticket: '', merged: [] });
  return projects.get(id)!;
}

export function steps(flow: Flow): Step[] {
  const prefix: Step[] = flow.profile === 'Full' ? ['triage', 'plan', 'examine'] : ['plan'];
  const reviews: Step[] = flow.cross ? ['review', 'cross'] : ['review'];
  return [...prefix, 'implement', ...reviews, 'env', 'verify'];
}

export function model(a: Assignment) {
  if (a.agent === 'Claude') return a.tier === 'Pro' ? 'Opus' : 'Sonnet';
  return a.tier === 'Pro' ? 'Sol' : 'Terra';
}

export function publish(project: Project) {
  project.live = copy(project.draft);
  project.version++;
}

function attempt(run: Run, step: Step, assignment = run.flow.assignments[step]) {
  const number = run.history.filter(item => item.step === step).length + 1;
  const sha = run.round ? '7ea210' + run.round : '7ea210b';
  const external = step === 'review' && run.flow.reviewer === 'external';
  run.history.push({ ...assignment, step, number, status: 'running', sha, receipt: external ? 'requested' : undefined });
}

export function start(project: Project, ticket: Ticket) {
  if (!project.enabled || ticket.needs.some(id => !project.merged.includes(id))) return;
  if (project.runs[ticket.id]) {
    project.duplicate = true;
    return;
  }
  project.duplicate = false;
  const run: Run = { version: project.version, flow: copy(project.live), history: [], done: false, stale: false, round: 0, trigger: project.trigger };
  attempt(run, run.flow.profile === 'Full' ? 'triage' : 'plan');
  project.runs[ticket.id] = run;
}

export function acceptReport(run: Run, report: Attempt) {
  const current = run.history.at(-1);
  if (!current || run.done || current.status !== 'running' || report.step !== current.step || report.number !== current.number || report.sha !== current.sha) {
    run.stale = true;
    return;
  }
  if (current.receipt === 'requested') {
    current.receipt = 'delivered';
    return;
  }
  if (current.receipt === 'delivered') {
    current.receipt = 'claimed';
    return;
  }
  if (current.receipt === 'claimed') current.receipt = 'verified';
  current.status = 'accepted';
  const order = steps(run.flow);
  const next = order[order.indexOf(current.step) + 1];
  if (next) attempt(run, next);
  else run.done = true;
}

export function interrupt(run: Run, reason: Failure) {
  const current = run.history.at(-1);
  if (!current || current.status !== 'running') return;
  current.status = reason;
  if (reason === 'changes' && current.receipt === 'claimed') current.receipt = 'verified';
  run.stale = false;
  if (reason === 'changes' && run.round < run.flow.returns) {
    run.round++;
    attempt(run, run.flow.target);
  } else if (!current.receipt && reason === 'quota' && current.fallback === 'alternate' && current.account === run.flow.assignments[current.step].account) {
    retry(run, 'alternate');
  }
}

export function manualRework(run: Run) {
  if (run.history.at(-1)?.status !== 'changes') return;
  run.round++;
  attempt(run, run.flow.target);
}

export function retry(run: Run, target: 'same' | 'alternate' | 'remote' | 'cloud') {
  const current = run.history.at(-1);
  if (!current || run.done || current.status === 'running' || current.status === 'changes') return;
  const assignment = { ...current };
  if (current.receipt && target !== 'same') return;
  if (target === 'alternate') assignment.account = current.account === 'A' ? 'B' : 'A';
  if (target === 'remote' || target === 'cloud') assignment.machine = target;
  attempt(run, current.step, assignment);
}
