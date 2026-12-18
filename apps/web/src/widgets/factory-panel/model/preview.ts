import { reactive, ref } from 'vue';
import { createGraph, route, type Graph, type Profile, type Step } from './previewGraph';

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
  profile: Profile;
  returns: number;
  target: 'implement' | 'plan';
  assignments: Record<Step, Assignment>;
  graphs: Record<Profile, Graph>;
};
type Attempt = Assignment & { step: Step; number: number; status: 'running' | Failure | 'accepted'; sha: string; receipt?: 'requested' | 'delivered' | 'claimed' | 'verified' };
type Run = { version: number; flow: Flow; history: Attempt[]; done: boolean; stale: boolean; round: number; trigger: string };
type Project = {
  enabled: boolean;
  version: number;
  live: Flow;
  draft: Flow;
  run?: Run;
  trigger: string;
  duplicate: boolean;
  merged: boolean;
};

export const factoryMode = ref<'graph' | 'work'>('graph');
export const previewActive = ref(false);
export const selectedProject = ref('');
const projects = reactive(new Map<string, Project>());

export function defaults(): Flow {
  const role = (tier: Assignment['tier'] = 'Balanced'): Assignment =>
    ({ agent: 'Codex', machine: 'local', effort: 'high', tier, account: 'A', fallback: 'wait' });
  return {
    profile: 'Lite', reviewer: 'session', returns: 1, target: 'implement',
    graphs: { Lite: createGraph('Lite'), Full: createGraph('Full') },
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
  if (!projects.has(id)) projects.set(id, { enabled: false, version: 1, live: defaults(), draft: defaults(), trigger: 'factory-inbox', duplicate: false, merged: false });
  return projects.get(id)!;
}

export function graphFor(flow: Flow) {
  return flow.graphs[flow.profile];
}

export function assignmentFor(flow: Flow, step: Step): Assignment {
  return flow.assignments[step] ?? defaults().assignments.verify;
}

export function reworkTarget(flow: Flow, step: Step) {
  const { steps } = route(graphFor(flow));
  const target = steps.indexOf(flow.target);
  return target >= 0 && target < steps.indexOf(step) ? flow.target : undefined;
}

export function model(a: Assignment) {
  if (a.agent === 'Claude') return a.tier === 'Pro' ? 'Opus' : 'Sonnet';
  return a.tier === 'Pro' ? 'Sol' : 'Terra';
}

export function publish(project: Project) {
  project.live = copy(project.draft);
  project.version++;
}

function attempt(run: Run, step: Step, assignment = assignmentFor(run.flow, step)) {
  const number = run.history.filter(item => item.step === step).length + 1;
  const sha = run.round ? '7ea210' + run.round : '7ea210b';
  const external = step === 'review' && run.flow.reviewer === 'external';
  run.history.push({ ...assignment, step, number, status: 'running', sha, receipt: external ? 'requested' : undefined });
}

export function start(project: Project) {
  if (!project.enabled) return;
  const order = route(graphFor(project.live));
  if (!order.complete || !order.steps[0]) return;
  if (project.run) {
    project.duplicate = true;
    return;
  }
  project.duplicate = false;
  const run: Run = { version: project.version, flow: copy(project.live), history: [], done: false, stale: false, round: 0, trigger: project.trigger };
  attempt(run, order.steps[0]);
  project.run = run;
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
  const order = route(graphFor(run.flow)).steps;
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
  const target = reworkTarget(run.flow, current.step);
  if (reason === 'changes' && target && run.round < run.flow.returns) {
    run.round++;
    attempt(run, target);
  } else if (!current.receipt && reason === 'quota' && current.fallback === 'alternate' && current.account === assignmentFor(run.flow, current.step).account) {
    retry(run, 'alternate');
  }
}

export function manualRework(run: Run) {
  const current = run.history.at(-1);
  if (current?.status !== 'changes') return;
  const target = reworkTarget(run.flow, current.step);
  if (!target) return;
  run.round++;
  attempt(run, target);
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
