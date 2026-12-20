import { t } from '../../../shared/lib/i18n/i18n';
import { BerthCallError, call } from '../../../entities/session';
import { isDefaultName } from './builtInRules';
import { fromConditionList, isObject, toConditionList, type ConditionList, type Json, type JsonObject } from './conditionRows';
import { readExternalReviewer, readChain, readFactoryMap, readPreReview, readPreReviewExecutor, setFactoryRouting, writeChain, type ChainEntry, type ExternalReviewer, type PreReviewExecutor } from './routeTargets';

export type RuleDraft = { raw: JsonObject; id: string; name: string; enabled: boolean; cooldownSecs: number | null; conditions: ConditionList; actions: Json[] };
export type RouterDraft = { raw: JsonObject; mode: string; fallback: ChainEntry[]; preReview: ChainEntry[]; stages: Record<string, ChainEntry[]>; roles: Record<string, ChainEntry[]>; preReviewExecutor: PreReviewExecutor | undefined; externalReviewer: ExternalReviewer; rules: RuleDraft[] };
export type Loaded = { draft: RouterDraft; path: string };

const ACTIONS_KEY = `then`;
const text = (value: Json | undefined, fallback = '') => (typeof value === 'string' ? value : fallback);

function toRule(value: Json): RuleDraft {
  const raw = isObject(value) ? value : {};
  return {
    raw,
    id: text(raw.id),
    name: isDefaultName(text(raw.id), text(raw.name)) ? '' : text(raw.name),
    enabled: raw.enabled !== false,
    cooldownSecs: typeof raw.auto_cooldown_secs === 'number' ? raw.auto_cooldown_secs : null,
    conditions: toConditionList(raw.when ?? { any: [] }),
    actions: Array.isArray(raw[ACTIONS_KEY]) ? raw[ACTIONS_KEY] : [],
  };
}

function toDraft(json: string): RouterDraft {
  const parsed = JSON.parse(json) as Json;
  const raw = isObject(parsed) ? parsed : {};
  const stages = readFactoryMap(raw, 'stages');
  const preReview = stages.pre_review ?? readPreReview(raw);
  return {
    raw,
    mode: text(raw.mode, 'suggest'),
    fallback: readChain(raw.fallback),
    preReview,
    stages,
    roles: readFactoryMap(raw, 'roles'),
    preReviewExecutor: readPreReviewExecutor(raw),
    externalReviewer: readExternalReviewer(raw),
    rules: (Array.isArray(raw.rule) ? raw.rule : []).map(toRule),
  };
}

function ruleJson(rule: RuleDraft): JsonObject {
  const out: JsonObject = { ...rule.raw, id: rule.id, name: rule.name, enabled: rule.enabled, when: fromConditionList(rule.conditions) };
  out[ACTIONS_KEY] = rule.actions;
  if (rule.cooldownSecs === null) delete out.auto_cooldown_secs;
  else out.auto_cooldown_secs = rule.cooldownSecs;
  return out;
}

export function setStageChain(draft: RouterDraft, stage: string, chain: ChainEntry[]) {
  if (chain.length) draft.stages[stage] = chain;
  else delete draft.stages[stage];
  if (stage === 'pre_review') draft.preReview = chain;
}

export function draftJson(draft: RouterDraft): string {
  const out: JsonObject = { ...draft.raw, mode: draft.mode, fallback: writeChain(draft.fallback), rule: draft.rules.map(ruleJson) };
  return JSON.stringify(setFactoryRouting(out, draft.stages, draft.roles, draft.preReview, draft.preReviewExecutor));
}

export function newRule(taken: string[]): RuleDraft {
  let n = taken.length + 1;
  while (taken.includes(`rule-${n}`)) n++;
  return { ...toRule({ id: `rule-${n}`, name: '', enabled: true, when: { any: [] } }), actions: [{ next_in_chain: {} }] };
}

async function routerCall(request: Record<string, Record<string, unknown>>): Promise<Loaded> {
  const reply = await call(request);
  if (!('RouterConfig' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return { draft: toDraft(reply.RouterConfig.json), path: reply.RouterConfig.path };
}

export const loadRouter = () => routerCall({ GetRouterConfig: {} });
export const saveRouter = (draft: RouterDraft) => routerCall({ SaveRouterConfig: { json: draftJson(draft) } });
