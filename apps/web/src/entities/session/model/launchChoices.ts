import { computed, shallowRef, type MaybeRefOrGetter, toValue } from 'vue';

type OfferedChoice = { value: string; name: string; efforts?: string[] };
type OfferedOption = { category: string; current: string; choices: OfferedChoice[] };

export type LaunchModel = { value: string; label: string; efforts: string[] };

const DEFAULT_MODEL = 'default';
const GENERIC_EFFORTS = ['low', 'medium', 'high'];
const CLAUDE_EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max'];

const STATIC_MODELS: Readonly<Record<string, LaunchModel[]>> = {
  claude: ['opus', 'sonnet', 'haiku', 'fable', 'opus[1m]', 'sonnet[1m]'].map((value) => ({ value, label: value, efforts: CLAUDE_EFFORTS })),
};
const STATIC_EFFORTS: Readonly<Record<string, string[]>> = { claude: CLAUDE_EFFORTS };

type Live = { models: LaunchModel[]; defaultEfforts: string[] | null };
const live = shallowRef<ReadonlyMap<string, Live>>(new Map());

export function rememberLaunchChoices(provider: string, options: OfferedOption[]): void {
  const model = options.find((option) => option.category === 'Model');
  if (!model?.choices.length) return;
  const effort = options.find((option) => option.category === 'ThoughtLevel');
  const current = effort?.choices.map((choice) => choice.value);
  const entries = model.choices.map((choice) => ({ value: choice.value, label: choice.name, efforts: choice.efforts ?? (choice.value === model.current ? current : undefined) ?? [] }));
  const next: Live = {
    models: entries.filter((entry) => entry.value !== DEFAULT_MODEL),
    defaultEfforts: entries.find((entry) => entry.value === DEFAULT_MODEL)?.efforts.filter(Boolean) ?? null,
  };
  live.value = new Map(live.value).set(provider, next);
}

export function useLaunchChoices(provider: MaybeRefOrGetter<string | null>) {
  const known = computed(() => {
    const id = toValue(provider);
    return id ? (live.value.get(id) ?? null) : null;
  });
  const models = computed<LaunchModel[]>(() => {
    const id = toValue(provider);
    return known.value?.models ?? (id ? (STATIC_MODELS[id] ?? []) : []);
  });
  const fallbackEfforts = computed(() => {
    const id = toValue(provider);
    return (id ? STATIC_EFFORTS[id] : undefined) ?? GENERIC_EFFORTS;
  });
  function effortsFor(model: string | null): string[] {
    const chosen = model ? models.value.find((entry) => entry.value === model) : null;
    const listed = chosen ? chosen.efforts : model ? [] : (known.value?.defaultEfforts ?? []);
    return listed.length ? listed : fallbackEfforts.value;
  }
  return { models, effortsFor };
}
