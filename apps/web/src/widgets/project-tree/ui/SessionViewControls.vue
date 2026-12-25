<script setup lang="ts">
import { computed, nextTick, ref, useTemplateRef } from 'vue';
import { AGENT_KIND_LABEL } from '../../../entities/session';
import { activeSessionView, activeSessionViewId, removeSessionView, saveSessionView, sessionLayout, sessionFilters, sessionFilterCount as filterCount, sessionQuickFilters, sessionViews, treeQuery, workspaceSessionLayout, VIEW_AGENTS, VIEW_GROUPS, VIEW_ORDERS, VIEW_STATUSES, type SessionView } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import { Pencil, SlidersHorizontal } from '../../../shared/ui/icons';
import { VButton, VCheckbox, VInputText, VSelect, VSelectButton, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import SheetPopover from '../../../shared/ui/SheetPopover.vue';


import MultiFilterSelect from '../../../shared/ui/MultiFilterSelect.vue';

const props = defineProps<{ caption?: boolean; workspace?: boolean; projects: { id: string; name: string }[] }>();
const draft = ref<SessionView | null>(null);
const popover = useTemplateRef<InstanceType<typeof SheetPopover>>('popover');
const shown = ref(false);
const viewLabel = (view: SessionView) => view.name || t(view.id === 'projects' ? 'workbench.sessionView.byProject' : view.id === 'active' ? 'workbench.sessionView.active' : 'workbench.sessionView.recent');
const option = <Value extends string>(value: Value, label: string) => ({ value, label });
const statusOptions = computed(() => VIEW_STATUSES.map((id) => option(id, t(`workbench.sessionView.${id}`))));
const views = computed(() => sessionViews.value.map((view) => option(view.id, viewLabel(view))));
const groups = computed(() => VIEW_GROUPS.map((id) => option(id, t(`workbench.sessionView.${id}`))));
const orders = computed(() => VIEW_ORDERS.map((id) => option(id, t(id === 'recent' ? 'workbench.sessionView.activity' : `workbench.sessionView.${id}`))));
const agents = computed(() => VIEW_AGENTS.map((id) => option(id, AGENT_KIND_LABEL[id])));
const projects = computed(() => props.projects.map((project) => option(project.id, project.name)));
const layouts = computed(() => [option('recent', t('workbench.sessionView.recent')), option('tree', t(props.workspace ? 'workbench.sessionView.byProject' : 'workbench.sessionView.tree'))]);
const layoutModel = computed({
  get: () => (props.workspace ? workspaceSessionLayout : sessionLayout).value,
  set: (value: string | string[] | null) => { if (value === 'recent' || value === 'tree') (props.workspace ? workspaceSessionLayout : sessionLayout).value = value; },
});

const toolbar = useTemplateRef<{ $el?: HTMLElement }>('toolbar');
const queryInput = useTemplateRef<{ $el: HTMLElement }>('queryInput');
const viewNameInput = useTemplateRef<{ $el: HTMLElement }>('viewNameInput');
const saveAsButton = useTemplateRef<{ $el?: HTMLElement }>('saveAsButton');
const phone = useIsPhone();
const focusTrigger = () => toolbar.value?.$el?.focus({ preventScroll: true });
function focusSearch() {
  if (!shown.value) toolbar.value?.$el?.click();
  else queryInput.value?.$el.focus();
}
function opened() {
  shown.value = true;
  if (props.workspace && !phone.value) void nextTick(() => queryInput.value?.$el.focus());
}
defineExpose({ focusSearch });

function setFilter<K extends 'statuses' | 'projects' | 'agents'>(key: K, value: (typeof sessionFilters.value)[K] | null) {
  sessionQuickFilters.value = { ...sessionQuickFilters.value, [key]: value ?? [] };
}

function selectView(id: string) {
  activeSessionViewId.value = id;
  sessionQuickFilters.value = {};
  draft.value = null;
}

function focusDraftInput() {
  void nextTick(() => {
    const el = viewNameInput.value?.$el;
    if (el instanceof HTMLInputElement) el.focus({ preventScroll: true });
    else el?.querySelector<HTMLInputElement>('input')?.focus({ preventScroll: true });
  });
}

function edit() {
  const view = activeSessionView.value;
  if (!view.name) return;
  draft.value = { ...view };
  focusDraftInput();
}

function saveAs() {
  const { statuses, projects, agents, includeOpenTabs, laterOnly } = sessionFilters.value;
  draft.value = { ...activeSessionView.value, id: '', name: '', statuses: [...statuses], includeOpenTabs, laterOnly, projects: [...projects], agents: [...agents] };
  focusDraftInput();
}

function cancelDraft() {
  draft.value = null;
  void nextTick(() => saveAsButton.value?.$el?.focus({ preventScroll: true }));
}

function save() {
  if (!draft.value?.name.trim()) return;
  const isNew = !draft.value.id;
  saveSessionView(isNew ? { ...draft.value, ...sessionFilters.value } : draft.value);
  if (isNew) sessionQuickFilters.value = {};
  draft.value = null;
}

function remove() {
  if (!draft.value?.name) return;
  removeSessionView(draft.value.id);
  draft.value = null;
}
</script>

<template>
  <VButton ref="toolbar" size="small" severity="secondary" :outlined="!phone" :text="phone" :class="['filters-trigger', caption ? 'captioned' : 'vr-compact-icon']" v-tooltip="t('workbench.sessionView.filters')" :aria-label="filterCount ? t('workbench.sessionView.filtersWithCount', { count: filterCount }) : t('workbench.sessionView.filters')" :aria-expanded="shown" aria-haspopup="dialog" data-testid="session-filter-options" @click="popover?.toggle($event)">
    <template #icon>
      <span class="filter-content">
        <SlidersHorizontal :size="14" aria-hidden="true" />
        <span v-if="caption" class="filter-caption">{{ t('workbench.filter') }}{{ filterCount ? ` ${filterCount}` : '' }}</span>
      </span>
      <span v-if="filterCount" class="filter-dot" aria-hidden="true" data-testid="session-filters-active" />
    </template>
  </VButton>
  <SheetPopover ref="popover" :label="t('workbench.sessionView.filters')" :title="t('workbench.sessionView.filters')" close-testid="session-filters-close" sheet-testid="session-filters-sheet" @show="opened" @hide="shown = false; draft = null" @after-hide="focusTrigger">
    <template #header-actions>
      <VIconButton v-if="activeSessionView.name" :label="t('workbench.sessionView.settings')" :aria-expanded="!!draft" data-testid="session-view-settings" @click="edit">
        <template #icon><Pencil :size="16" aria-hidden="true" /></template>
      </VIconButton>
    </template>
  <div class="session-controls" data-testid="session-view-controls">
    <div v-if="!phone" class="controls-heading">
      <strong>{{ t('workbench.sessionView.filters') }}</strong>
      <VIconButton v-if="activeSessionView.name" :label="t('workbench.sessionView.settings')" :aria-expanded="!!draft" data-testid="session-view-settings" @click="edit">
        <template #icon><Pencil :size="14" /></template>
      </VIconButton>
    </div>
    <VInputText v-if="workspace && !phone" ref="queryInput" v-model="treeQuery" class="filter-field" :placeholder="t('common.search')" :aria-label="t('workbench.viewSearch', { view: t('workbench.focus.all') })" data-testid="tree-filter" />
    <VSelect :model-value="activeSessionView.id" :options="views" class="filter-field vr-wrap-select" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.savedViews')" data-testid="session-saved-view" @update:model-value="selectView" />
    <div class="filter-options">
      <MultiFilterSelect class="filter-field" append-to="body" :model-value="sessionFilters.statuses" @update:model-value="setFilter('statuses', $event)" :options="statusOptions" :placeholder="t('workbench.sessionView.allStatuses')" :aria-label="t('workbench.sessionView.status')" data-testid="session-quick-status" />
      <VCheckbox :model-value="sessionFilters.includeOpenTabs" @update:model-value="sessionQuickFilters = { ...sessionQuickFilters, includeOpenTabs: $event === true }" :label="t('workbench.sessionView.includeOpenTabs')" v-tooltip="t('workbench.sessionView.openTabsHint')" :aria-description="t('workbench.sessionView.openTabsHint')" data-testid="session-include-open-tabs" />
      <VCheckbox :model-value="sessionFilters.laterOnly" @update:model-value="sessionQuickFilters = { ...sessionQuickFilters, laterOnly: $event === true }" :label="t('workbench.sessionView.laterOnly')" data-testid="session-later-only" />
      <MultiFilterSelect class="filter-field" :append-to="phone ? 'body' : 'self'" :model-value="sessionFilters.projects" @update:model-value="setFilter('projects', $event)" :options="projects" :placeholder="t('workbench.sessionView.allProjects')" :aria-label="t('workbench.sessionView.project')" :filter="!phone" data-testid="session-quick-projects" />
      <MultiFilterSelect class="filter-field" :append-to="phone ? 'body' : 'self'" :model-value="sessionFilters.agents" @update:model-value="setFilter('agents', $event)" :options="agents" :placeholder="t('workbench.sessionView.allAgents')" :aria-label="t('workbench.sessionView.agent')" :filter="!phone" data-testid="session-quick-agents" />
    </div>
    <VButton v-if="!draft" ref="saveAsButton" text severity="secondary" size="small" class="save-view" :label="t('workbench.sessionView.saveAsView')" data-testid="session-save-as-view" @click="saveAs" />
    <form v-if="draft" class="view-editor" data-testid="session-view-editor" @submit.prevent="save" @keydown.esc.stop.prevent="cancelDraft">
      <div class="fields">
        <label>{{ t('workbench.sessionView.groupBy') }}<VSelect v-model="draft.group" :options="groups" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.groupBy')" /></label>
        <label>{{ t('workbench.sessionView.sortBy') }}<VSelect v-model="draft.sort" :options="orders" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.sortBy')" /></label>
      </div>
      <div class="controls save">
        <VInputText ref="viewNameInput" v-model="draft.name" data-testid="session-view-name" maxlength="28" required :placeholder="t('workbench.sessionView.viewName')" :aria-label="t('workbench.sessionView.viewName')" />
        <VButton type="submit" size="small" :disabled="!draft.name.trim()" :label="t('workbench.sessionView.save')" />
      </div>
      <p v-if="!draft.id" class="hint">{{ t('workbench.sessionView.saveAsHint') }}</p>
      <VButton v-if="draft.id" type="button" text severity="danger" size="small" :label="t('workbench.sessionView.delete')" @click="remove" />
    </form>
    <VSelectButton v-if="!workspace && activeSessionView.group === 'layout'" class="layout" v-model="layoutModel" :options="layouts" :label="t('workbench.sessionView.layoutLabel')" />
  </div>
  </SheetPopover>
</template>

<style scoped>
.session-controls {
  display: grid;
  grid-template-columns: minmax(0, 1fr);
  gap: var(--vr-space-1);
  width: min(240px, calc(100vw - 48px));
}
.controls-heading {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-1);
}
.controls-heading strong { min-width: 0; overflow-wrap: anywhere; }
.controls-heading > button { flex: none; }
.filter-field { width: 100%; min-width: 0; }
.filters-trigger { position: relative; flex: none; }
.filter-content { display: inline-flex; align-items: center; gap: 6px; }
.filters-trigger.captioned {
  --filter-control-size: var(--vr-size-control);
  width: auto;
  min-height: var(--filter-control-size);
  padding-inline: var(--vr-space-2);
  white-space: nowrap;
}
:root[data-vr-viewport='phone'] .filters-trigger.captioned { --filter-control-size: var(--vr-size-row-touch); }
.captioned .filter-dot { display: none; }
@container sidebar-view-controls (max-width: 195px) {
  .filters-trigger.captioned {
    width: var(--filter-control-size);
    justify-content: center;
    padding-inline: 0;
  }
  .filter-caption { display: none; }
  .captioned .filter-dot { display: block; }
}

.filter-dot { position: absolute; inset-block-start: 4px; inset-inline-end: 4px; width: 5px; height: 5px; border-radius: 50%; background: var(--vr-color-accent); }

.controls {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--vr-space-1);
}
.filter-options { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--vr-space-1); }
.view-editor {
  display: grid;
  min-height: 0;
  max-height: 36dvh;
  overflow: auto;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}
.fields {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--vr-space-2);
}
.fields label {
  display: grid;
  min-width: 0;
  gap: var(--vr-space-1);
}
.controls > *, .fields label > * {
  min-width: 0;
}
.save-view { justify-self: start; }
:root[data-vr-viewport='phone'] .session-controls .save-view { min-height: var(--vr-size-touch); }
.save {
  grid-template-columns: minmax(0, 1fr) auto;
}
.hint {
  margin: 0;
  color: var(--vr-color-text-muted);
}
:root[data-vr-viewport='phone'] .session-controls { width: 100%; gap: var(--vr-space-2); padding-top: var(--vr-space-2); }
:root[data-vr-viewport='phone'] .filter-options { gap: var(--vr-space-2); }
</style>
