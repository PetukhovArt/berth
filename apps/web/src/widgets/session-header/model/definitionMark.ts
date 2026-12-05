import { computed, type ComputedRef } from 'vue';
import { Bot } from '../../../shared/ui/icons';
import { t } from '../../../shared/lib/i18n/i18n';
import type { MenuAction } from '../../../shared/lib/menuAction';
import { ORG_SCOPE, PERSONAL_SCOPE, recordedDefinition, shortDefinitionVersion, useKnownDefinitions, useTeamOrg, workspaceOfScope } from '../../../entities/session';

type DefinitionState = 'current' | 'newer' | 'removed';
export type DefinitionMark = { label: string; tooltip: string; state: DefinitionState; mark: string };

export function useDefinitionMark(definition: () => string | null | undefined): { shown: ComputedRef<DefinitionMark | null>; item: ComputedRef<MenuAction | null> } {
  const known = useKnownDefinitions();
  const org = useTeamOrg();
  const recorded = computed(() => recordedDefinition(definition()));

  const scopeWord = computed(() => {
    const scope = recorded.value?.scope;
    if (!scope || scope === PERSONAL_SCOPE) return null;
    if (scope === ORG_SCOPE) return t('agents.definition.org');
    const id = workspaceOfScope(scope);
    return org.value?.workspaces.find((workspace) => workspace.id === id)?.name ?? id;
  });

  const onHub = computed(() => {
    const listed = known.value;
    const at = recorded.value;
    if (!listed || !at) return undefined;
    return listed.find((entry) => entry.scope === at.scope && entry.name === at.name) ?? null;
  });

  const shown = computed<DefinitionMark | null>(() => {
    const at = recorded.value;
    if (!at) return null;
    const found = onHub.value;
    const newest = found?.version;
    const state: DefinitionState = found === null ? 'removed' : newest && at.version && newest !== at.version ? 'newer' : 'current';
    const workspace = at.scope !== ORG_SCOPE && scopeWord.value ? t('agents.definition.workspace', { name: scopeWord.value }) : scopeWord.value;
    const lines = [[t('agents.definition.agentDefinition', { name: at.name }), workspace].filter(Boolean).join(' · ')];
    if (at.version) lines.push(t('agents.definition.started', { version: shortDefinitionVersion(at.version) }));
    if (state === 'newer' && newest) lines.push(t('agents.definition.newer', { version: shortDefinitionVersion(newest) }));
    if (state === 'removed') lines.push(t('agents.definition.removedTip'));
    const mark = state === 'newer' ? t('agents.definition.newerShort') : state === 'removed' ? t('agents.definition.removed') : '';
    return { label: [at.name, scopeWord.value].filter(Boolean).join(' · '), tooltip: lines.join('\n'), state, mark };
  });

  const item = computed<MenuAction | null>(() => {
    const mark = shown.value;
    return mark ? { label: [mark.label, mark.mark].filter(Boolean).join(' · '), hint: mark.tooltip, icon: Bot, testid: 'session-menu-definition', run: () => undefined } : null;
  });

  return { shown, item };
}
