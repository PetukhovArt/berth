import { onScopeDispose, shallowRef, watch, type ShallowRef } from 'vue';
import { parseCheck, type RuleCheck, type RuleDraft } from '../../../entities/rule';
import { BerthCallError, call, describeError } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';

const CHECK_DELAY_MS = 300;

export type DraftCheck = { json: string; result: RuleCheck | null; failure: string | null };
type Drafts = Readonly<ShallowRef<ReadonlyMap<string, RuleDraft>>>;

function hubJson(reply: Awaited<ReturnType<typeof call>>): string {
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.Hub.json;
}

async function checkRule(json: string): Promise<RuleCheck> {
  const raw = hubJson(await call({ CheckRule: { rule_json: json } }));
  const checked = parseCheck(raw);
  if (!checked) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: raw }));
  return checked;
}

export async function publishDraft(draft: RuleDraft, base: string): Promise<string> {
  const raw = hubJson(await call({ PublishRule: { hub: draft.hub, id: draft.id, base, rule_json: JSON.stringify(draft.ast) } }));
  const reply: unknown = JSON.parse(raw);
  const rule = typeof reply === 'object' && reply !== null && 'rule' in reply ? (reply.rule as Record<string, unknown> | null) : null;
  return typeof rule?.version === 'string' ? rule.version : '';
}

export function useDraftChecks(drafts: Drafts): Readonly<ShallowRef<ReadonlyMap<string, DraftCheck>>> {
  const checks = shallowRef<ReadonlyMap<string, DraftCheck>>(new Map());
  const timers = new Map<string, ReturnType<typeof setTimeout>>();

  function settle(key: string, json: string, outcome: Partial<DraftCheck>) {
    const current = checks.value.get(key);
    if (current?.json !== json) return;
    const next = new Map(checks.value);
    next.set(key, { ...current, ...outcome });
    checks.value = next;
  }

  async function run(key: string, json: string) {
    try {
      settle(key, json, { result: await checkRule(json), failure: null });
    } catch (error) {
      settle(key, json, { result: null, failure: describeError(error) });
    }
  }

  watch(
    drafts,
    (all) => {
      const next = new Map(checks.value);
      for (const key of next.keys()) {
        if (all.has(key)) continue;
        next.delete(key);
        clearTimeout(timers.get(key));
        timers.delete(key);
      }
      for (const [key, draft] of all) {
        const json = JSON.stringify(draft.ast);
        if (next.get(key)?.json === json) continue;
        next.set(key, { json, result: null, failure: null });
        clearTimeout(timers.get(key));
        timers.set(
          key,
          setTimeout(() => {
            timers.delete(key);
            void run(key, json);
          }, CHECK_DELAY_MS),
        );
      }
      checks.value = next;
    },
    { immediate: true },
  );
  onScopeDispose(() => timers.forEach((timer) => clearTimeout(timer)));
  return checks;
}
