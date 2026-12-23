export type StepKind = 'post' | 'ask' | 'wait' | 'if' | 'send_prompt';
export type ReadOnlyStepKind = 'run_agent' | 'transition' | 'card' | 'deliver' | 'create_issues' | 'reply_threads';
export type RuleStep =
  | { path: string; kind: StepKind; editable: true; detail: string; thenSteps: RuleStep[]; elseSteps: RuleStep[] }
  | { path: string; kind: string; editable: false; detail: string; thenSteps: RuleStep[]; elseSteps: RuleStep[] };
type RuleTrigger = { on: string; source: string | null; filtered: boolean; every: string | null; minInterval: string | null };

type Raw = Record<string, unknown>;

const KINDS: readonly StepKind[] = ['post', 'ask', 'wait', 'if', 'send_prompt'];
const READ_ONLY_KINDS: readonly ReadOnlyStepKind[] = ['run_agent', 'transition', 'card', 'deliver', 'create_issues', 'reply_threads'];
const record = (value: unknown): Raw => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : {});
const text = (value: unknown): string => (typeof value === 'string' ? value : typeof value === 'number' || typeof value === 'boolean' ? String(value) : '');
const joined = (...parts: string[]) => parts.filter(Boolean).join(' · ');

export function triggerOf(ast: unknown): RuleTrigger {
  const trigger = record(record(ast).trigger);
  const source = trigger.source;
  const name = typeof source === 'string' ? (source === 'any' ? null : source) : (Object.keys(record(source))[0] ?? null);
  const schedule = record(record(source).schedule);
  return { on: text(trigger.on), source: name, filtered: trigger.filter !== undefined && trigger.filter !== null, every: text(schedule.every) || null, minInterval: text(trigger.min_interval) || null };
}

function condition(value: unknown): string {
  const filter = record(value);
  const [op] = Object.keys(filter);
  if (!op) return '';
  const args = filter[op];
  if (op === 'eq' && Array.isArray(args)) return `${text(args[0])} = ${text(args[1])}`;
  if (op === 'exists') return `${text(args)}?`;
  if (op === 'not') return `not ${condition(args)}`;
  if ((op === 'gt' || op === 'lt') && Array.isArray(args)) return `${text(args[0])} ${op === 'gt' ? '>' : '<'} ${text(args[1])}`;
  return op;
}

function target(value: unknown): string {
  const to = record(value);
  if ('agent' in to) return text(to.agent);
  if ('agent_on_branch' in to) return text(to.agent_on_branch);
  if ('new_agent' in to) return text(record(to.new_agent).worktree);
  return '';
}

function detailOf(kind: StepKind, body: Raw): string {
  switch (kind) {
    case 'post':
      return `#${text(body.channel)}`;
    case 'ask':
      return text(body.text);
    case 'wait':
      return joined(text(body.id) || text(record(body.until).on) || text(body.for), text(body.timeout));
    case 'if':
      return text(body.id) || condition(body.cond);
    case 'send_prompt':
      return target(body.to);
  }
}

function readOnlyDetailOf(kind: ReadOnlyStepKind, body: Raw): string {
  switch (kind) {
    case 'run_agent':
      return joined(text(body.role) || text(body.harness), text(body.project)) || text(body.id);
    case 'transition':
      return [text(body.from), text(body.to)].filter(Boolean).join(' → ') || text(body.id);
    case 'card': {
      const stage = text(body.stage);
      const source = text(body.from) || text(body.report);
      return (stage && stage !== source ? joined(stage, source) : stage || source) || text(body.id);
    }
    case 'deliver':
      return joined(text(body.via) || 'push', text(body.to) || text(body.from));
    case 'create_issues':
      return joined(text(body.parent), text(body.slices)) || text(body.id);
    case 'reply_threads':
      return text(body.report) || text(body.id);
  }
}

function stepsAt(value: unknown, prefix: string): RuleStep[] {
  if (!Array.isArray(value)) return [];
  return value.map((item, index): RuleStep => {
    const raw = record(item);
    const path = prefix ? `${prefix}.${index}` : String(index);
    const editable = KINDS.find((known) => known in raw);
    if (editable) {
      const body = record(raw[editable]);
      return {
        path,
        kind: editable,
        editable: true,
        detail: detailOf(editable, body),
        thenSteps: editable === 'if' ? stepsAt(body.then, `${path}.then`) : [],
        elseSteps: editable === 'if' ? stepsAt(body.else, `${path}.else`) : [],
      };
    }
    const rawKind = Object.keys(raw)[0] ?? 'unknown';
    const body = record(raw[rawKind]);
    const known = READ_ONLY_KINDS.find((each) => each === rawKind);
    return {
      path,
      kind: rawKind,
      editable: false,
      detail: known ? readOnlyDetailOf(known, body) : text(body.id) || text(body.note),
      thenSteps: [],
      elseSteps: [],
    };
  });
}

export function stepsOf(ast: unknown): RuleStep[] {
  return stepsAt(record(record(ast).reaction).steps, '');
}

export function triggerSummary(trigger: RuleTrigger): string {
  return joined(trigger.source ?? '', trigger.every ?? trigger.minInterval ?? '');
}

export function stepAt(ast: unknown, path: string): RuleStep | null {
  const find = (steps: RuleStep[]): RuleStep | null => {
    for (const step of steps) {
      if (step.path === path) return step;
      const inner = find(step.thenSteps) ?? find(step.elseSteps);
      if (inner) return inner;
    }
    return null;
  };
  return find(stepsOf(ast));
}
