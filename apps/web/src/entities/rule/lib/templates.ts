import type { RuleAst } from './draft';

export type RuleTemplate = 'blank' | 'schedule' | 'webhook';

export const RULE_TEMPLATES: readonly RuleTemplate[] = ['blank', 'schedule', 'webhook'];

const HOUR_MS = 3_600_000;
const WEBHOOK_MIN_INTERVAL = '5s';

const sendPrompt = () => ({ send_prompt: { to: { agent: '' }, text: '' } });

function triggerOf(template: RuleTemplate, now: number): Record<string, unknown> {
  switch (template) {
    case 'blank':
      return { on: '' };
    case 'schedule':
      return { on: 'schedule.due', source: { schedule: { at_ms: Math.ceil(now / HOUR_MS) * HOUR_MS } } };
    case 'webhook':
      return { on: 'webhook.called', source: { webhook: {} }, min_interval: WEBHOOK_MIN_INTERVAL };
  }
}

export function newRuleAst(template: RuleTemplate, name: string, scope: string, now: number): RuleAst {
  return { v: 1, name, scope, trigger: triggerOf(template, now), reaction: { steps: template === 'blank' ? [] : [sendPrompt()] } };
}
