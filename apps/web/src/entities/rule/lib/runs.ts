import type { CanvasRule, RuleRun, StepState } from '../model/types';

export const TRIGGER_PATH = 'trigger';

export type RunTone = 'done' | 'failed' | 'running' | 'other';

export function runTone(run: RuleRun): RunTone {
  if (run.status === 'done') return 'done';
  if (run.status === 'failed' || run.status === 'abandoned') return 'failed';
  if (run.status === 'live') return 'running';
  return 'other';
}

export function isPaintable(rule: CanvasRule, run: RuleRun): boolean {
  return run.version === rule.version && run.steps.length > 0;
}

export function paintOf(rule: CanvasRule, run: RuleRun | null): Map<string, StepState> | null {
  if (!run || !isPaintable(rule, run)) return null;
  const paint = new Map<string, StepState>(run.steps.map((step) => [step.path, step.state]));
  paint.set(TRIGGER_PATH, 'done');
  return paint;
}

export function stoppedAt(run: RuleRun): string | null {
  return run.steps.find((step) => step.state === 'waiting' || step.state === 'failed')?.path ?? null;
}

export function shortVersion(version: string): string {
  return version.slice(0, 7);
}
