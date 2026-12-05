import type { CanvasRule, RuleSkip } from '../model/types';

const BADGED: readonly string[] = ['pending', 'denied', 'disabled'];
const BY_PERSON = /^turned off by (.+)$/;

type TurnedOff = { by: 'person'; name: string } | { by: 'hub'; reason: string };
export type RuleBadge = { status: string; off: TurnedOff | null; agent: string | null };

export function turnedOff(rule: CanvasRule): TurnedOff | null {
  if (rule.status !== 'disabled') return null;
  if (rule.disabled_by) return { by: 'person', name: rule.disabled_by.name };
  if (!rule.disabled_reason) return null;
  const name = BY_PERSON.exec(rule.disabled_reason)?.[1];
  return name ? { by: 'person', name } : { by: 'hub', reason: rule.disabled_reason };
}

export function ruleStatus(rule: CanvasRule): RuleBadge {
  return { status: rule.status, off: turnedOff(rule), agent: rule.waiting?.agent ?? null };
}

export function ruleBadge(rule: CanvasRule): RuleBadge | null {
  return BADGED.includes(rule.status) || rule.waiting ? ruleStatus(rule) : null;
}

export function freshSkip(rule: CanvasRule): RuleSkip | null {
  const skip = rule.last_skip;
  return skip && skip.at > (rule.last_run_at ?? 0) ? skip : null;
}
