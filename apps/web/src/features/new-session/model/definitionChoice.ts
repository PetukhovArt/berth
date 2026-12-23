import { computed, onBeforeUnmount, shallowRef, watch, type ShallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { definitionRef, listDefinitions, onHubChanged, ORG_SCOPE, PERSONAL_SCOPE, useTeamOrg, workspaceOfScope, type AgentDefinition } from '../../../entities/session';
import { movePresetsOnce } from './presets';

const LAST_KEY = 'berth.newSession.definition';

export type HarnessInfo = { label: string; block: string | null };

export const NO_DEFINITION = '';

export type DefinitionOption = {
  value: string;
  title: string;
  meta: string;
  scope: string | null;
  disabled: boolean;
  reason: string | null;
  definition: AgentDefinition | null;
};

type DefinitionGroup = { label: string; items: DefinitionOption[] };

function readLast(): Record<string, string> {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(LAST_KEY) ?? '{}');
    return parsed && typeof parsed === 'object' && !Array.isArray(parsed) ? (parsed as Record<string, string>) : {};
  } catch {
    return {};
  }
}

function writeLast(project: string, chosen: string | null): void {
  try {
    localStorage.setItem(LAST_KEY, JSON.stringify({ ...readLast(), [project]: chosen ?? '' }));
  } catch {
    return;
  }
}

export function useDefinitionChoice(project: ShallowRef<string | null>, harnessOf: (harness: string) => HarnessInfo, shouldRestore: () => boolean) {
  const listed = shallowRef<AgentDefinition[]>([]);
  const loaded = shallowRef(false);
  const chosen = shallowRef<string | null>(null);
  const org = useTeamOrg();
  let restoredFor: string | null = null;
  let generation = 0;

  function scopeLabel(scope: string): string | null {
    if (scope === PERSONAL_SCOPE) return null;
    if (scope === ORG_SCOPE) return t('agents.newSession.definitionOrg');
    const workspace = workspaceOfScope(scope);
    return org.value?.workspaces.find((item) => item.id === workspace)?.name ?? workspace;
  }

  function optionOf(definition: AgentDefinition): DefinitionOption {
    const harness = definition.harness ? harnessOf(definition.harness) : null;
    const reason = definition.error ?? harness?.block ?? definition.unavailable;
    return {
      value: definitionRef(definition),
      title: definition.title ?? definition.name,
      meta: definition.error ? '' : [harness?.label, definition.model, definition.effort, definition.setup].filter(Boolean).join(' · '),
      scope: scopeLabel(definition.scope),
      disabled: !!reason,
      reason,
      definition,
    };
  }

  const options = computed(() => listed.value.map(optionOf));
  const none = computed<DefinitionOption>(() => ({ value: NO_DEFINITION, title: t('agents.newSession.noDefinition'), meta: t('agents.newSession.noDefinitionHint'), scope: null, disabled: false, reason: null, definition: null }));
  const groups = computed<DefinitionGroup[]>(() => {
    const personal = options.value.filter((option) => option.definition?.scope === PERSONAL_SCOPE);
    const team = options.value.filter((option) => option.definition?.scope !== PERSONAL_SCOPE);
    return [
      { label: '', items: [none.value] },
      ...(personal.length ? [{ label: t('agents.newSession.definitionsPersonal'), items: personal }] : []),
      ...(team.length ? [{ label: org.value ? t('agents.newSession.definitionsTeam', { host: org.value.host }) : t('agents.newSession.definitionsTeamPlain'), items: team }] : []),
    ];
  });
  const picked = computed(() => options.value.find((option) => option.value === chosen.value && !option.disabled) ?? null);

  function restore(id: string) {
    if (restoredFor === id) return;
    restoredFor = id;
    const last = readLast()[id];
    chosen.value = last && options.value.some((option) => option.value === last && !option.disabled) ? last : null;
  }

  async function load() {
    const mine = ++generation;
    const id = project.value;
    try {
      let list = await listDefinitions(id);
      if (await movePresetsOnce(list).catch(() => false)) list = await listDefinitions(id);
      if (mine !== generation) return;
      listed.value = list;
    } catch {
      if (mine !== generation) return;
      listed.value = [];
    }
    loaded.value = true;
    if (id && shouldRestore()) restore(id);
  }

  function choose(value: string | null) {
    chosen.value = value || null;
    if (project.value) writeLast(project.value, chosen.value);
  }

  watch([project, shouldRestore], () => void load(), { immediate: true });
  onBeforeUnmount(onHubChanged(() => void load()));

  return { groups, picked, chosen, loaded, empty: computed(() => loaded.value && !listed.value.length), choose };
}
