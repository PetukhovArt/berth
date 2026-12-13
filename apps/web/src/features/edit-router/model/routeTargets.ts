import { isObject, type Json, type JsonObject } from './conditionRows';

export type ChainEntry = { kind: string; model: string; effort: string };

const PRE_REVIEW = 'pre_review';
const object = (value: Json | undefined): JsonObject => isObject(value) ? value : {};

function toEntry(entry: Json): ChainEntry {
  const [kind = '', model = '', ...effort] = (typeof entry === 'string' ? entry : '').split(':');
  return { kind: kind.trim(), model: model.trim(), effort: effort.join(':').trim() };
}

export const newTarget = (kind = 'codex'): ChainEntry => ({ kind, model: '', effort: '' });
export const readChain = (value: Json | undefined): ChainEntry[] => Array.isArray(value) ? value.map(toEntry) : [];

export function writeChain(chain: ChainEntry[]): string[] {
  return chain.filter((entry) => entry.kind).map(({ kind, model, effort }) =>
    effort ? `${kind}:${model}:${effort}` : model ? `${kind}:${model}` : kind,
  );
}

export function readPreReview(raw: JsonObject): ChainEntry[] {
  return readChain(object(object(raw.factory).stages)[PRE_REVIEW]);
}

export function setPreReview(config: JsonObject, chain: ChainEntry[]): JsonObject {
  const factory = { ...object(config.factory) };
  const stages = { ...object(factory.stages) };
  const preReview = writeChain(chain);
  if (preReview.length) stages[PRE_REVIEW] = preReview;
  else delete stages[PRE_REVIEW];
  if (Object.keys(stages).length) factory.stages = stages;
  else delete factory.stages;

  const out = { ...config };
  if (Object.keys(factory).length) out.factory = factory;
  else delete out.factory;
  return out;
}
