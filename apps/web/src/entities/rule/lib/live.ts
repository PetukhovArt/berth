import type { CanvasRule, RuleCanvas, RuleCanvases, RuleRun } from '../model/types';
import { isPaintable } from './runs';

const KEPT_RUNS = 5;

export function liveRun(rule: CanvasRule): RuleRun | null {
  const newest = rule.runs.reduce<RuleRun | null>((best, run) => (!best || run.created_at > best.created_at ? run : best), null);
  return newest && newest.status === 'live' && isPaintable(rule, newest) ? newest : null;
}

function withRunIn(canvas: RuleCanvas, ruleId: string, run: RuleRun): RuleCanvas | null {
  const index = canvas.rules.findIndex((rule) => rule.id === ruleId);
  const rule = canvas.rules[index];
  if (!rule) return null;
  const known = rule.runs.find((each) => each.id === run.id);
  if (known && known.updated_at > run.updated_at) return null;
  const runs = [run, ...rule.runs.filter((each) => each.id !== run.id)].sort((a, b) => b.created_at - a.created_at).slice(0, KEPT_RUNS);
  const rules = canvas.rules.slice();
  rules[index] = { ...rule, runs, last_run_at: Math.max(rule.last_run_at ?? 0, run.created_at) };
  return { ...canvas, rules };
}

export function withRun(canvases: RuleCanvases, hub: string, ruleId: string, run: RuleRun): RuleCanvases | null {
  if (hub === 'personal') {
    const personal = canvases.personal ? withRunIn(canvases.personal, ruleId, run) : null;
    return personal ? { ...canvases, personal } : null;
  }
  const team = canvases.team;
  if (hub !== 'team' || !team?.canvas) return null;
  const canvas = withRunIn(team.canvas, ruleId, run);
  return canvas ? { ...canvases, team: { ...team, canvas } } : null;
}
