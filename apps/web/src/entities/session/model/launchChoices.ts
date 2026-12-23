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

function modelName(choice: OfferedChoice | undefined, choices: OfferedChoice[]): string | null {
  if (!choice) return null;
  if (choice.value !== DEFAULT_MODEL) return choice.name;
  const advertised = choice.description?.split(' · ', 1)[0]?.trim();
  return advertised && choices.some((entry) => entry.value !== DEFAULT_MODEL && entry.name === advertised) ? advertised : null;
}

export function rememberLaunchChoices(provider: string, options: OfferedOption[], launched: Launched): void {
  const model = options.find((option) => option.category === 'Model');
  if (!model?.choices.length) return;
  const effort = options.find((option) => option.category === 'ThoughtLevel');
  const current = effort?.choices.map((choice) => choice.value);
  const entries = model.choices.map((choice) => ({ value: choice.value, label: choice.name, efforts: choice.efforts ?? (choice.value === model.current ? current : undefined) ?? [] }));
  const before = live.value.get(provider);
  const listedDefault = model.choices.find((choice) => choice.value === DEFAULT_MODEL);
  const defaultModel = listedDefault
    ? modelName(listedDefault, model.choices)
    : modelName(launched.model ? undefined : model.choices.find((choice) => choice.value === model.current), model.choices) ?? before?.defaultModel ?? null;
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
  const defaultModel = computed(() => {
    const name = known.value?.defaultModel?.trim();
    if (!name) return null;
    return models.value.some((entry) => entry.label === name || entry.value === name) ? name : null;
  });
  function knownEffortsFor(model: string | null): string[] | null {
    const chosen = model ? models.value.find((entry) => entry.value === model) : null;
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
