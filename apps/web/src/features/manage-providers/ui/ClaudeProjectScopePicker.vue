<script setup lang="ts">
import { computed, nextTick, shallowRef, watch } from 'vue';
import { useBerth } from '../../../entities/session';
import { useConnectors } from '../../../shared/api/connectors/api';
import { readClaudeProjectOrigin } from '../../../shared/api/providers';
import { gitOriginProject, parseGitProjectScope, type GitProjectScope } from '../../../shared/api/claudeProjectScopes';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VCheckbox, VIconButton, VInputText, VMessage, vTooltip } from '../../../shared/ui/kit';
import { ChevronDown, ChevronRight, Github, Gitlab, Plus, Search, X } from '../../../shared/ui/icons';
import { addScopeRules, projectScopeTree, removeScopeRules, scopeNodeState, type ClaudeScopeDraft, type ScopeNode } from '../model/claudeProjectTree';

const draft = defineModel<ClaudeScopeDraft>({ required: true });
const manual = defineModel<string>('manual', { required: true });
const props = defineProps<{ busy: boolean }>();
const berth = useBerth();
const connectors = useConnectors();
const projects = shallowRef<GitProjectScope[]>([]);
const loading = shallowRef(false);
const unavailable = shallowRef(0);
const failures = shallowRef(0);
const refresh = shallowRef(0);
const repoRoots = computed(() => [...new Set([...(berth?.entities.value.projects.values() ?? [])].map((project) => project.repo_path))].sort());
watch([() => JSON.stringify(repoRoots.value), refresh], async (_, __, onCleanup) => {
  const roots = repoRoots.value;
  let active = true;
  onCleanup(() => { active = false; });
  loading.value = true;
  unavailable.value = failures.value = 0;
  const found = new Map<string, GitProjectScope>();
  let next = 0;
  let missing = 0;
  let failed = 0;
  await Promise.all(Array.from({ length: Math.min(4, roots.length) }, async () => {
    while (active && next < roots.length) {
      const repo = roots[next++];
      if (!repo) continue;
      try {
        const project = gitOriginProject(await readClaudeProjectOrigin(repo));
        if (project) found.set(project.key, project);
        else missing++;
      } catch { failed++; }
    }
  }));
  if (!active) return;
  projects.value = [...found.values()];
  unavailable.value = missing;
  failures.value = failed;
  loading.value = false;
}, { immediate: true });

const parsed = computed(() => draft.value.rules.flatMap((rule) => {
  const scope = parseGitProjectScope(rule);
  return scope ? [scope] : [];
}));
const invalid = computed(() => draft.value.rules.filter((rule) => !parseGitProjectScope(rule)));
const rootNodes = computed(() => projectScopeTree(projects.value, draft.value.rules, connectors.connectors.value));
const expanded = shallowRef<ReadonlySet<string>>(new Set(parsed.value.flatMap((scope) => {
  if (scope.kind === 'host') return [scope.key];
  const segments = scope.path.split('/');
  return [scope.host, ...segments.slice(0, scope.kind === 'project' ? -1 : undefined).map((_, index) => `${scope.host}/${segments.slice(0, index + 1).join('/')}/*`)];
})));
const search = shallowRef('');
const query = computed(() => search.value.trim().toLowerCase());
type VisibleRow = { node: ScopeNode; depth: number; open: boolean; state: ReturnType<typeof scopeNodeState> };
const visible = computed(() => {
  const walk = (node: ScopeNode, depth: number, parentMatched: boolean): VisibleRow[] => {
    const matched = parentMatched || node.scope.key.toLowerCase().includes(query.value);
    const open = !!query.value || expanded.value.has(node.scope.key);
    const children = open ? node.children.flatMap((child) => walk(child, depth + 1, matched)) : [];
    if (!matched && !children.length) return [];
    return [{ node, depth, open, state: scopeNodeState(node, parsed.value) }, ...children];
  };
  return rootNodes.value.flatMap((node) => walk(node, 0, false));
});
const manualScope = computed(() => parseGitProjectScope(manual.value));
const selectedCount = computed(() => parsed.value.length);

function setRules(rules: string[]) {
  draft.value = { ...draft.value, rules };
}
function toggleNode(row: VisibleRow, checked: unknown) {
  if (props.busy || loading.value || draft.value.all || row.state.inherited) return;
  const { node, state } = row;
  const keys = node.scope.kind === 'project' ? [node.scope.key] : state.selectable.map((leaf) => leaf.key);
  setRules(checked === true ? addScopeRules(draft.value.rules, keys) : removeScopeRules(draft.value.rules, keys));
}
function toggleWildcard(row: VisibleRow, checked: unknown) {
  if (props.busy || row.state.inherited) return;
  setRules(checked === true ? addScopeRules(draft.value.rules, [row.node.scope.key]) : removeScopeRules(draft.value.rules, [row.node.scope.key]));
}
function narrow(row: VisibleRow, event: MouseEvent) {
  const { node, state } = row;
  if (props.busy || loading.value || !state.own || state.inherited || !node.knownLeaves.length) return;
  const checkbox = event.currentTarget instanceof HTMLElement ? event.currentTarget.closest('.scope-future')?.querySelector<HTMLInputElement>('input[type=checkbox]') : null;
  setRules(addScopeRules(removeScopeRules(draft.value.rules, [node.scope.key]), node.knownLeaves.map((leaf) => leaf.key)));
  void nextTick(() => checkbox?.focus());
}
function toggleOpen(key: string) {
  const next = new Set(expanded.value);
  if (next.has(key)) next.delete(key);
  else next.add(key);
  expanded.value = next;
}
function clearSearch() {
  search.value = '';
  document.getElementById('claude-project-search')?.focus();
}
function toggleAll(checked: unknown) {
  draft.value = { ...draft.value, all: checked === true, confirmedAll: false };
}
function confirmAll(checked: unknown) {
  draft.value = { ...draft.value, confirmedAll: checked === true };
}
function addManual() {
  const scope = manualScope.value;
  if (!scope || props.busy) return;
  setRules(addScopeRules(draft.value.rules, [scope.key]));
  const next = new Set(expanded.value).add(scope.host);
  if (scope.kind !== 'host') {
    const parts = scope.path.split('/');
    const depth = parts.length - (scope.kind === 'project' ? 1 : 0);
    for (let i = 0; i < depth; i++) next.add(`${scope.host}/${parts.slice(0, i + 1).join('/')}/*`);
  }
  expanded.value = next;
  search.value = '';
  manual.value = '';
  document.getElementById('claude-manual-scope')?.focus();
}
</script>

<template>
  <div class="scope-picker" data-testid="claude-project-scope-tree">
    <div class="scope-heading">
      <VCheckbox :model-value="draft.all" :indeterminate="!draft.all && draft.rules.length > 0" :label="t('settings.claudeAccounts.allProjects')" :disabled="busy" data-testid="claude-project-all" @update:model-value="toggleAll" />
      <span v-if="!draft.all" class="scope-meta">{{ t('settings.claudeAccounts.scopeCount', { count: selectedCount }) }}</span>
    </div>
    <VMessage v-if="draft.all && !draft.confirmedAll" severity="warn" data-testid="claude-project-all-warning">
      <VCheckbox :model-value="draft.confirmedAll" :label="t('settings.claudeAccounts.confirmAllProjects')" :disabled="busy" data-testid="claude-profile-allow-any-git" @update:model-value="confirmAll" />
    </VMessage>
    <span v-if="draft.all && draft.confirmedAll" class="scope-meta">{{ t('settings.claudeAccounts.allProjectsHint') }}</span>
    <template v-if="!draft.all">
      <span class="scope-meta">{{ t('settings.claudeAccounts.projectScopeHint') }}</span>
      <div class="scope-search">
        <Search :size="14" aria-hidden="true" />
        <VInputText class="scope-text" id="claude-project-search" v-model="search" :placeholder="t('settings.claudeAccounts.searchProjects')" :aria-label="t('settings.claudeAccounts.searchProjects')" size="small" data-testid="claude-project-search" />
        <VIconButton v-if="search" type="button" class="vr-compact-icon" :label="t('settings.claudeAccounts.clearSearch')" @click="clearSearch"><template #icon><X :size="14" aria-hidden="true" /></template></VIconButton>
      </div>
      <div class="scope-tree" role="list" :aria-label="t('settings.claudeAccounts.allowedProjects')" :aria-busy="loading" data-testid="claude-project-list">
        <div v-for="row in visible" :key="row.node.scope.key" class="scope-entry" role="listitem" :data-scope="row.node.scope.key" :style="{ '--scope-depth': Math.min(row.depth, 5) }">
          <div class="scope-row">
            <VIconButton v-if="row.node.scope.kind !== 'project'" type="button" class="scope-disclosure" :label="t(row.open ? 'settings.claudeAccounts.collapseScope' : 'settings.claudeAccounts.expandScope', { name: row.node.scope.key })" :aria-expanded="row.open" :disabled="!!query" data-testid="claude-scope-expand" @click="toggleOpen(row.node.scope.key)">
              <template #icon><component :is="row.open ? ChevronDown : ChevronRight" :size="14" aria-hidden="true" /></template>
            </VIconButton>
            <span v-else class="scope-spacer" aria-hidden="true" />
            <VCheckbox :model-value="row.state.checked" :indeterminate="row.state.indeterminate" :disabled="busy || loading || row.state.inherited || (row.node.scope.kind !== 'project' && (row.state.own || !row.state.selectable.length))" :aria-label="row.node.scope.key" data-testid="claude-scope-check" @update:model-value="value => toggleNode(row, value)">
              <span class="scope-label" v-tooltip="row.state.inherited ? t('settings.claudeAccounts.inheritedScope') : row.node.scope.key">
                <component :is="row.node.forge === 'github' ? Github : Gitlab" v-if="row.node.scope.kind === 'host' && row.node.forge !== 'other'" :size="14" aria-hidden="true" />
                <span v-if="row.node.scope.kind === 'host'"><template v-for="(part, index) in row.node.label.split('.')" :key="index">{{ index ? '.' : '' }}<wbr v-if="index" />{{ part }}</template></span><span v-else>{{ row.node.label }}</span>
              </span>
            </VCheckbox>
            <span v-if="row.state.own && row.node.scope.kind !== 'project'" class="scope-meta scope-rule">{{ t('settings.claudeAccounts.withFuture') }}</span>
            <span v-else-if="row.state.inherited" class="scope-meta">{{ t('settings.claudeAccounts.inheritedLabel') }}</span>
            <span v-else-if="row.node.scope.kind === 'project' && !row.node.known" class="scope-meta">{{ t('settings.claudeAccounts.savedOffline') }}</span>
            <span v-else-if="row.node.scope.kind !== 'project' && row.node.knownLeaves.length" class="scope-meta scope-count">{{ row.state.selected }}/{{ row.node.knownLeaves.length }}</span>
          </div>
          <div v-if="row.open && row.node.scope.kind !== 'project' && !row.state.inherited && (!query || row.node.scope.key.toLowerCase().includes(query))" class="scope-future">
            <VCheckbox :model-value="row.state.own" :label="t('settings.claudeAccounts.includeFuture')" :aria-label="`${t('settings.claudeAccounts.includeFuture')}: ${row.node.scope.key}`" :disabled="busy" data-testid="claude-scope-future" @update:model-value="value => toggleWildcard(row, value)" />
            <VButton v-if="row.state.own && row.node.knownLeaves.length" text severity="secondary" size="small" type="button" :label="t('settings.claudeAccounts.onlyKnownProjects')" :disabled="busy || loading" data-testid="claude-scope-narrow" @click="event => narrow(row, event)" />
          </div>
        </div>
        <p v-if="!visible.length" class="scope-meta scope-empty">{{ t('settings.claudeAccounts.noProjectMatches') }}</p>
      </div>
      <div v-if="loading || unavailable || failures || connectors.error.value" class="scope-discovery scope-meta" aria-live="polite">
        <span v-if="loading">{{ t('settings.claudeAccounts.loadingProjects') }}</span>
        <span v-else-if="unavailable || failures">{{ t('settings.claudeAccounts.originsUnavailable', { count: unavailable + failures }) }}</span>
        <span v-if="connectors.error.value">{{ t('settings.claudeAccounts.connectorUnavailable') }}</span>
        <VButton v-if="!loading && (failures || connectors.error.value)" type="button" size="small" text :label="t('settings.claudeAccounts.retryDiscovery')" @click="refresh++; void connectors.list()" />
      </div>
      <div v-if="invalid.length" class="scope-invalid" data-testid="claude-project-invalid">
        <span class="scope-meta">{{ t('settings.claudeAccounts.invalidSavedRules') }}</span>
        <div v-for="rule in invalid" :key="rule" class="scope-row">
          <span class="scope-invalid-rule">{{ rule }}</span>
          <VIconButton type="button" :label="t('settings.claudeAccounts.removeRule', { name: rule })" :disabled="busy" data-testid="claude-scope-remove-invalid" @click="setRules(removeScopeRules(draft.rules, [rule]))"><template #icon><X :size="14" aria-hidden="true" /></template></VIconButton>
        </div>
      </div>
      <div class="scope-manual">
        <label for="claude-manual-scope" class="scope-meta">{{ t('settings.claudeAccounts.addManualScope') }}</label>
        <div class="scope-manual-field">
          <VInputText class="scope-text" id="claude-manual-scope" v-model="manual" size="small" placeholder="github.com/owner/*" data-testid="claude-project-manual" :disabled="busy" :invalid="!!manual.trim() && !manualScope" @keydown.enter.prevent="addManual" />
          <VButton type="button" severity="secondary" size="small" outlined :aria-label="t('settings.claudeAccounts.addRule')" :disabled="!manualScope || busy" data-testid="claude-project-add-rule" @click="addManual"><template #icon><Plus :size="14" aria-hidden="true" /></template></VButton>
        </div>
        <span class="scope-meta">{{ t(manual.trim() && !manualScope ? 'settings.claudeAccounts.invalidManualScope' : 'settings.claudeAccounts.manualScopeHint') }}</span>
      </div>
      <span v-if="!draft.rules.length" class="scope-meta" data-testid="claude-project-empty">{{ t('settings.claudeAccounts.chooseProjects') }}</span>
    </template>
  </div>
</template>

<style scoped>
.scope-picker, .scope-manual, .scope-invalid { display: grid; min-width: 0; gap: var(--vr-space-2); }
.scope-heading, .scope-row, .scope-discovery { display: flex; align-items: center; gap: var(--vr-space-2); min-width: 0; }
.scope-heading { justify-content: space-between; }
.scope-meta { color: var(--vr-color-text-muted); font-size: var(--vr-font-size-xs); overflow-wrap: anywhere; min-width: 0; }
.scope-search { display: flex; align-items: center; gap: var(--vr-space-2); min-width: 0; color: var(--vr-color-text-muted); }
.scope-text { flex: 1; min-width: 0; }
.scope-search > svg { flex: 0 0 auto; }
.scope-tree { border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); max-block-size: min(19rem, 38vh); overflow: auto; overscroll-behavior: contain; padding: var(--vr-space-1); }
.scope-entry { min-width: 0; }
.scope-row { min-block-size: 32px; padding-inline-start: calc(var(--scope-depth, 0) * var(--vr-space-2)); }
.scope-disclosure, .scope-spacer { flex: 0 0 24px; width: 24px; min-width: 24px; }
.scope-disclosure { padding-inline: 0; }
.scope-row :deep(.vr-checkbox) { flex: 1; min-width: 0; }
.scope-row :deep(.vr-checkbox-label) { display: flex; align-items: center; flex: 1; min-width: 0; overflow-wrap: anywhere; }
.scope-label { display: flex; align-items: center; gap: var(--vr-space-1); min-width: 0; overflow-wrap: anywhere; }
.scope-label > svg { flex: 0 0 auto; }
.scope-count { flex: 0 0 auto; font-variant-numeric: tabular-nums; white-space: nowrap; }
.scope-rule { font-size: var(--vr-font-size-2xs); text-align: end; }
.scope-future { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-1) var(--vr-space-2); padding-inline-start: calc(var(--scope-depth, 0) * var(--vr-space-2) + 32px); padding-block-end: var(--vr-space-1); }
.scope-future :deep(.vr-checkbox-label) { font-size: var(--vr-font-size-xs); overflow-wrap: anywhere; min-width: 0; }
.scope-empty { margin: var(--vr-space-2); }
.scope-discovery { flex-wrap: wrap; }
.scope-manual-field { display: flex; align-items: center; gap: var(--vr-space-2); }
.scope-invalid-rule { flex: 1; min-width: 0; overflow-wrap: anywhere; font-size: var(--vr-font-size-xs); }
@media (pointer: coarse) {
  .scope-row { min-block-size: var(--vr-size-touch); }
  .scope-row :deep(.vr-checkbox-label), .scope-heading :deep(.vr-checkbox-label) { display: flex; align-items: center; min-block-size: var(--vr-size-touch); }
  .scope-disclosure, .scope-spacer { flex-basis: var(--vr-size-touch); width: var(--vr-size-touch); min-width: var(--vr-size-touch); }
  .scope-future { padding-inline-start: calc(var(--scope-depth, 0) * var(--vr-space-2) + var(--vr-size-touch) + var(--vr-space-2)); }
}
</style>
