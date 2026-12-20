import { isObject, type Json, type JsonObject } from './conditionRows';

export type ChainEntry = { kind: string; model: string; effort: string };
export type PreReviewExecutor = 'cli' | 'external';
export type ExternalReviewer = { label: string | null; keyConfigured: boolean };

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

export function readFactoryMap(raw: JsonObject, section: 'stages' | 'roles'): Record<string, ChainEntry[]> {
  const source = object(object(raw.factory)[section]);
  const out: Record<string, ChainEntry[]> = {};
  for (const [key, value] of Object.entries(source)) {
    const chain = readChain(value);
    if (chain.length) out[key] = chain;
  }
  return out;
}

export function readPreReviewExecutor(raw: JsonObject): PreReviewExecutor | undefined {
  const executor = object(raw.factory).pre_review_executor;
  if (executor === 'dot') return 'external';
  return executor === 'cli' || executor === 'external' ? executor : undefined;
}

const nonBlank = (value: Json | undefined): string | null =>
  typeof value === 'string' && value.trim() ? value.trim() : null;

export function readExternalReviewer(raw: JsonObject): ExternalReviewer {
  const factory = object(raw.factory);
  const id = nonBlank(factory.external_reviewer_id);
  return {
    label: id ? nonBlank(factory.external_reviewer_name) ?? id : null,
    keyConfigured: id !== null && nonBlank(factory.external_reviewer_public_key) !== null,
  };
}

function serializeMap(map: Record<string, ChainEntry[]>): JsonObject {
  const out: JsonObject = {};
  for (const [key, entries] of Object.entries(map)) {
    const written = writeChain(entries);
    if (written.length) out[key] = written;
  }
  return out;
}

export function setFactoryRouting(
  config: JsonObject,
  stages: Record<string, ChainEntry[]>,
  roles: Record<string, ChainEntry[]>,
  preReview: ChainEntry[],
  executor?: PreReviewExecutor,
): JsonObject {
  const factory = { ...object(config.factory) };
  if (executor !== undefined && !(executor === 'external' && factory.pre_review_executor === 'dot')) {
    factory.pre_review_executor = executor;
  }
  const mergedStages: Record<string, ChainEntry[]> = { ...stages, [PRE_REVIEW]: preReview };
  const writtenStages = serializeMap(mergedStages);
  if (Object.keys(writtenStages).length) factory.stages = writtenStages;
  else delete factory.stages;

  const writtenRoles = serializeMap(roles);
  if (Object.keys(writtenRoles).length) factory.roles = writtenRoles;
  else delete factory.roles;

  const out = { ...config };
  if (Object.keys(factory).length) out.factory = factory;
  else delete out.factory;
  return out;
}
