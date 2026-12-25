import { computed, shallowRef, type MaybeRefOrGetter, toValue } from 'vue';

type OfferedChoice = { value: string; name: string; description?: string | null; efforts?: string[] };
type OfferedOption = { category: string; current: string; choices: OfferedChoice[] };
type Launched = { model: string | null; effort: string | null };

export type LaunchModel = { value: string; label: string; efforts: string[] };

const DEFAULT_MODEL = 'default';
const GENERIC_EFFORTS = ['low', 'medium', 'high'];
const CLAUDE_EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max'];
const STORE_KEY = 'berth.launchChoices';

const STATIC_MODELS: Readonly<Record<string, LaunchModel[]>> = {
  claude: ['opus', 'sonnet', 'haiku', 'fable', 'opus[1m]', 'sonnet[1m]'].map((value) => ({ value, label: value, efforts: CLAUDE_EFFORTS })),
};
const STATIC_EFFORTS: Readonly<Record<string, string[]>> = { claude: CLAUDE_EFFORTS, antigravity: CLAUDE_EFFORTS };
const STATIC_DEFAULT_EFFORT: Readonly<Record<string, string>> = { claude: 'medium' };
const EFFORT_SAME_FOR_EVERY_MODEL = new Set(['claude']);

type Live = { models: LaunchModel[]; defaultEfforts: string[] | null; defaultModel?: string | null; defaultEffort?: string | null };

function readStored(): ReadonlyMap<string, Live> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(STORE_KEY) ?? '{}');
    return new Map(typeof parsed === 'object' && parsed !== null ? Object.entries(parsed as Record<string, Live>) : []);
  } catch {
    return new Map();
  }
}

const live = shallowRef<ReadonlyMap<string, Live>>(readStored());

function claudeModelName(text?: string | null): string | undefined {
  const match = text?.trim().match(/^(?:Claude[\s-]+)?(Opus|Sonnet|Haiku|Fable|Mythos)\b(?:[\s-]+(\d+(?:[.-]\d{1,2}\b)*))?/i);
  const family = match?.[1];
  if (!match || !family) return;
  const name = family.charAt(0).toUpperCase() + family.slice(1).toLowerCase();
  return match[2] ? `${name} ${match[2].replaceAll('-', '.')}` : name;
}

export function resolvedDefaultModel(choices: OfferedChoice[]): string | undefined {
  const defaultChoice = choices.find((choice) => choice.value === 'default');
  const advertised = defaultChoice?.description?.split(' · ', 1)[0]?.trim();
  if (!advertised) return;
  const name = claudeModelName(advertised);
  if (!name || name.includes(' ')) {
    return name ?? choices.find((choice) => choice.value !== 'default' && choice.name === advertised)?.name;
  }
  for (const choice of choices) {
    if (choice.value === 'default') continue;
    for (const text of [choice.name, choice.description, choice.value]) {
      const variant = claudeModelName(text);
      if (variant?.startsWith(`${name} `)) return variant;
    }
  }
  return name;
}

export function rememberLaunchChoices(provider: string, options: OfferedOption[], launched: Launched): void {
  const model = options.find((option) => option.category === 'Model');
  if (!model?.choices.length) return;
  const effort = options.find((option) => option.category === 'ThoughtLevel');
  const current = effort?.choices.map((choice) => choice.value);
  const entries = model.choices.map((choice) => ({ value: choice.value, label: choice.name, efforts: choice.efforts ?? (choice.value === model.current ? current : undefined) ?? [] }));
  const before = live.value.get(provider);
  const listedDefault = model.choices.find((choice) => choice.value === DEFAULT_MODEL);
  const previous = before?.defaultModel;
  const defaultModel = listedDefault
    ? resolvedDefaultModel(model.choices) ?? null
    : (!launched.model && model.choices.find(choice => choice.value === model.current)?.name)
      || (previous && model.choices.some(choice => choice.name === previous || choice.value === previous) ? previous : null);
  const next: Live = {
    models: entries.filter((entry) => entry.value !== DEFAULT_MODEL),
    defaultEfforts: entries.find((entry) => entry.value === DEFAULT_MODEL)?.efforts.filter(Boolean) ?? null,
    defaultModel,
    defaultEffort: (launched.effort ? null : effort?.current) || (before?.defaultEffort ?? null),
  };
  live.value = new Map(live.value).set(provider, next);
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify(Object.fromEntries(live.value)));
  } catch {
    return;
  }
}

export function rememberProviderCatalog(
  providers: readonly { provider: string; models: readonly { model: string; name: string; efforts?: string[] }[] }[],
): void {
  const next = new Map(live.value);
  let changed = false;
  for (const entry of providers) {
    if (!entry.models.length) continue;
    const before = next.get(entry.provider);
    const models: LaunchModel[] = entry.models.map((item) => ({
      value: item.model,
      label: item.name,
      efforts: item.efforts?.length ? [...item.efforts] : [],
    }));
    if (
      before
      && before.models.length === models.length
      && before.models.every(
        (m, i) =>
          m.value === models[i]!.value
          && m.label === models[i]!.label
          && m.efforts.join(',') === models[i]!.efforts.join(','),
      )
    ) continue;
    next.set(entry.provider, {
      models,
      defaultEfforts: before?.defaultEfforts ?? null,
      defaultModel: before?.defaultModel ?? null,
      defaultEffort: before?.defaultEffort ?? null,
    });
    changed = true;
  }
  if (!changed) return;
  live.value = next;
  try {
    localStorage.setItem(STORE_KEY, JSON.stringify(Object.fromEntries(next)));
  } catch {
    return;
  }
}

type FallbackChoice = { value: string; name: string; description: string | null; efforts?: string[] };
type FallbackOption = {
  id: string;
  name: string;
  category: 'Model' | 'ThoughtLevel';
  current: string;
  choices: FallbackChoice[];
  applies: 'now';
};

export function fallbackConfigOptions(
  provider: string | null | undefined,
  modelName?: string | null,
  effortName?: string | null,
): { modelOption?: FallbackOption; effortOption?: FallbackOption } {
  const id = provider?.trim() || null;
  if (!id) return {};
  const family = id.includes('-') ? id.split('-')[0]! : id;
  const known = live.value.get(id) ?? live.value.get(family) ?? null;
  const baseModels = known?.models.length ? [...known.models] : [...(STATIC_MODELS[id] ?? STATIC_MODELS[family] ?? [])];
  const rememberedModel = modelName?.trim() || null;
  const currentModel = rememberedModel || baseModels[0]?.value || null;
  if (!currentModel) return {};
  if (!baseModels.some((entry) => entry.value === currentModel)) {
    baseModels.unshift({ value: currentModel, label: currentModel, efforts: [] });
  }
  const choices: FallbackChoice[] = baseModels.map((entry) => ({
    value: entry.value,
    name: entry.label,
    description: null,
    efforts: entry.efforts,
  }));
  const modelOption: FallbackOption = {
    id: 'model',
    name: 'Model',
    category: 'Model',
    current: currentModel,
    choices,
    applies: 'now',
  };
  const selected = baseModels.find((entry) => entry.value === currentModel);
  const efforts = selected?.efforts.length
    ? selected.efforts
    : (known?.defaultEfforts?.length ? known.defaultEfforts : (STATIC_EFFORTS[id] ?? STATIC_EFFORTS[family] ?? []));
  if (!efforts.length) return { modelOption };
  const wantedEffort = effortName?.trim().toLowerCase() || '';
  const currentEffort =
    (wantedEffort && efforts.find((candidate) => candidate.toLowerCase() === wantedEffort))
    || efforts.find((candidate) => candidate === 'medium')
    || efforts[0]!;
  const effortOption: FallbackOption = {
    id: 'effort',
    name: 'Effort',
    category: 'ThoughtLevel',
    current: currentEffort,
    choices: efforts.map((effort) => ({ value: effort, name: effort, description: null })),
    applies: 'now',
  };
  return { modelOption, effortOption };
}

export function useLaunchChoices(provider: MaybeRefOrGetter<string | null>, fallback?: MaybeRefOrGetter<string | null>) {
  const known = computed(() => {
    const id = toValue(provider);
    return id ? live.value.get(id) ?? null : null;
  });
  const models = computed<LaunchModel[]>(() => {
    const id = toValue(fallback) ?? toValue(provider);
    return known.value?.models ?? (id ? (STATIC_MODELS[id] ?? []) : []);
  });
  const fallbackEfforts = computed(() => {
    const id = toValue(fallback) ?? toValue(provider);
    return (id ? STATIC_EFFORTS[id] : undefined) ?? GENERIC_EFFORTS;
  });
  const defaultModel = computed(() => known.value?.defaultModel?.trim() || null);
  function isOrchestratorModel(value: string, label?: string): boolean {
    return `${value} ${label ?? ''}`.toLowerCase().split(/[^a-z0-9]+/).includes('orchestrator');
  }
  function knownEffortsFor(model: string | null): string[] | null {
    const chosen = model ? models.value.find((entry) => entry.value === model) : null;
    if (chosen && isOrchestratorModel(chosen.value, chosen.label) && !chosen.efforts.length) return [];
    const listed = model ? chosen?.efforts : known.value?.defaultEfforts;
    return listed?.length ? listed : null;
  }
  function effortsFor(model: string | null): string[] {
    return knownEffortsFor(model) ?? fallbackEfforts.value;
  }
  function defaultEffortFor(model: string | null): string | null {
    const id = toValue(fallback) ?? toValue(provider);
    if (!id || (model && !EFFORT_SAME_FOR_EVERY_MODEL.has(id))) return null;
    return known.value?.defaultEffort ?? (toValue(provider) === id ? STATIC_DEFAULT_EFFORT[id] : undefined) ?? null;
  }
  return { models, effortsFor, knownEffortsFor, defaultModel, defaultEffortFor };
}
