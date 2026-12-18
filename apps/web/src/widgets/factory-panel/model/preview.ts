import { reactive } from 'vue';

export type Step = 'plan' | 'implement' | 'review' | 'cross' | 'env' | 'verify';
export type Route = 'codex' | 'remote' | 'cloud';
type Effort = 'medium' | 'high';
type Assignment = { route: Route; effort: Effort };
type Flow = { cross: boolean; assignments: Record<Step, Assignment> };
type Attempt = { step: Step; number: number; status: 'running' | 'expired' | 'accepted'; route: Route; effort: Effort };
type Run = { version: number; flow: Flow; history: Attempt[]; done: boolean; stale: boolean };
type Project = { enabled: boolean; version: number; live: Flow; draft: Flow; run: Run | null };

const projects = reactive(new Map<string, Project>());

function defaults(): Flow {
  const high = (): Assignment => ({ route: 'codex', effort: 'high' });
  return { cross: false, assignments: { plan: high(), implement: high(), review: high(), cross: { route: 'cloud', effort: 'high' }, env: { route: 'codex', effort: 'medium' }, verify: high() } };
}

function copy(flow: Flow): Flow {
  return JSON.parse(JSON.stringify(flow));
}

export function previewProject(id: string): Project {
  if (!projects.has(id)) projects.set(id, { enabled: false, version: 1, live: defaults(), draft: defaults(), run: null });
  return projects.get(id)!;
}

export function steps(flow: Flow): Step[] {
  return ['plan', 'implement', 'review', ...(flow.cross ? ['cross' as const] : []), 'env', 'verify'];
}

export function publish(project: Project) {
  project.live = copy(project.draft);
  project.version++;
}

function attempt(run: Run, step: Step, number: number) {
  run.history.push({ step, number, status: 'running', ...run.flow.assignments[step] });
}

export function start(project: Project) {
  if (!project.enabled || (project.run && !project.run.done)) return;
  const run: Run = { version: project.version, flow: copy(project.live), history: [], done: false, stale: false };
  attempt(run, 'plan', 1);
  project.run = run;
}

export function acceptReport(run: Run, report: Pick<Attempt, 'step' | 'number'>) {
  const current = run.history.at(-1);
  if (!current || run.done || current.status !== 'running' || report.step !== current.step || report.number !== current.number) {
    run.stale = true;
    return;
  }
  current.status = 'accepted';
  const order = steps(run.flow);
  const next = order[order.indexOf(current.step) + 1];
  if (next) attempt(run, next, 1);
  else run.done = true;
}

export function retry(run: Run) {
  const current = run.history.at(-1);
  if (current?.status === 'expired') attempt(run, current.step, current.number + 1);
}
