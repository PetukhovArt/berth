<script setup lang="ts">
import { computed, ref, useTemplateRef } from 'vue';
import { AGENT_KIND_LABEL } from '../../../entities/session';
import { activeSessionView, activeSessionViewId, removeSessionView, saveSessionView, sessionLayout, sessionFilters, sessionQuickFilters, sessionViews, VIEW_AGENTS, VIEW_GROUPS, VIEW_ORDERS, VIEW_STATUSES, type SessionView } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import { Pencil, SlidersHorizontal } from '../../../shared/ui/icons';
import { VButton, VInputText, VPopover, VSelect, VSelectButton, vTooltip } from '../../../shared/ui/kit';


import MultiFilterSelect from '../../../shared/ui/MultiFilterSelect.vue';

const props = defineProps<{ caption?: boolean; projects: { id: string; name: string }[] }>();
const draft = ref<SessionView | null>(null);
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const shown = ref(false);
const filterCount = computed(() => Object.values(sessionFilters.value).filter((values) => values.length > 0).length);
const viewLabel = (view: SessionView) => view.name || t(view.id === 'projects' ? 'workbench.sessionView.byProject' : view.id === 'active' ? 'workbench.sessionView.active' : 'workbench.sessionView.recent');
const option = <Value extends string>(value: Value, label: string) => ({ value, label });
const statusOptions = computed(() => VIEW_STATUSES.map((id) => option(id, t(`workbench.sessionView.${id}`))));
const views = computed(() => sessionViews.value.map((view) => option(view.id, viewLabel(view))));
const groups = computed(() => VIEW_GROUPS.map((id) => option(id, t(`workbench.sessionView.${id}`))));
const orders = computed(() => VIEW_ORDERS.map((id) => option(id, t(id === 'recent' ? 'workbench.sessionView.activity' : `workbench.sessionView.${id}`))));
const agents = computed(() => VIEW_AGENTS.map((id) => option(id, AGENT_KIND_LABEL[id])));
const projects = computed(() => props.projects.map((project) => option(project.id, project.name)));
const layouts = computed(() => [option('recent', t('workbench.sessionView.recent')), option('tree', t('workbench.sessionView.tree'))]);

function setFilter<K extends keyof typeof sessionFilters.value>(key: K, value: (typeof sessionFilters.value)[K] | null) {
  sessionQuickFilters.value = { ...sessionQuickFilters.value, [key]: value ?? [] };
}

function selectView(id: string) {
  activeSessionViewId.value = id;
  sessionQuickFilters.value = {};
  draft.value = null;
}

function edit() {
  const view = activeSessionView.value;
  if (view.name) draft.value = { ...view };
}

function saveAs() {
  const { statuses, projects, agents } = sessionFilters.value;
  draft.value = { ...activeSessionView.value, id: '', name: '', statuses: [...statuses], projects: [...projects], agents: [...agents] };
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
  <VButton size="small" severity="secondary" outlined :class="['filters-trigger', caption ? 'captioned' : 'vr-compact-icon']" v-tooltip="t('workbench.sessionView.filters')" :aria-label="filterCount ? t('workbench.sessionView.filtersWithCount', { count: filterCount }) : t('workbench.sessionView.filters')" :aria-expanded="shown" aria-haspopup="dialog" data-testid="session-filter-options" @click="popover?.toggle($event)">
    <template #icon>
      <span class="filter-content">
        <SlidersHorizontal :size="14" aria-hidden="true" />
        <span v-if="caption" class="filter-caption">{{ t('workbench.filter') }}{{ filterCount ? ` ${filterCount}` : '' }}</span>
      </span>
      <span v-if="filterCount" class="filter-dot" aria-hidden="true" data-testid="session-filters-active" />
    </template>
  </VButton>
  <VPopover ref="popover" @show="shown = true" @hide="shown = false; draft = null">
  <div class="session-controls" data-testid="session-view-controls">
    <strong>{{ t('workbench.sessionView.filters') }}</strong>
    <div class="controls">
      <VSelect :model-value="activeSessionView.id" :options="views" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.savedViews')" data-testid="session-saved-view" @update:model-value="selectView" />
      <VButton v-if="activeSessionView.name" text severity="secondary" size="small" :aria-label="t('workbench.sessionView.settings')" :aria-expanded="!!draft" data-testid="session-view-settings" @click="edit">
        <template #icon><Pencil :size="14" /></template>
      </VButton>
    </div>
    <div class="filter-options">
      <MultiFilterSelect :model-value="sessionFilters.statuses" @update:model-value="setFilter('statuses', $event)" :options="statusOptions" :placeholder="t('workbench.sessionView.allStatuses')" :aria-label="t('workbench.sessionView.status')" data-testid="session-quick-status" />
      <MultiFilterSelect :model-value="sessionFilters.projects" @update:model-value="setFilter('projects', $event)" :options="projects" :placeholder="t('workbench.sessionView.allProjects')" :aria-label="t('workbench.sessionView.project')" filter data-testid="session-quick-projects" />
      <MultiFilterSelect :model-value="sessionFilters.agents" @update:model-value="setFilter('agents', $event)" :options="agents" :placeholder="t('workbench.sessionView.allAgents')" :aria-label="t('workbench.sessionView.agent')" filter data-testid="session-quick-agents" />
    </div>
    <VButton v-if="!draft" text severity="secondary" size="small" class="save-view" :label="t('workbench.sessionView.saveAsView')" data-testid="session-save-as-view" @click="saveAs" />
    <form v-if="draft" class="view-editor" data-testid="session-view-editor" @submit.prevent="save" @keydown.esc.stop="draft = null">
      <div class="fields">
        <label>{{ t('workbench.sessionView.groupBy') }}<VSelect v-model="draft.group" :options="groups" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.groupBy')" /></label>
        <label>{{ t('workbench.sessionView.sortBy') }}<VSelect v-model="draft.sort" :options="orders" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.sortBy')" /></label>
      </div>
      <div class="controls save">
        <VInputText v-model="draft.name" data-testid="session-view-name" maxlength="28" required :placeholder="t('workbench.sessionView.viewName')" :aria-label="t('workbench.sessionView.viewName')" />
        <VButton type="submit" size="small" :disabled="!draft.name.trim()" :label="t('workbench.sessionView.save')" />
      </div>
      <p v-if="!draft.id" class="hint">{{ t('workbench.sessionView.saveAsHint') }}</p>
      <VButton v-if="draft.id" type="button" text severity="danger" size="small" :label="t('workbench.sessionView.delete')" @click="remove" />
    </form>
    <VSelectButton v-if="activeSessionView.group === 'layout'" class="layout" :model-value="sessionLayout" :options="layouts" :label="t('workbench.sessionView.layoutLabel')" @update:model-value="(value) => { if (value === 'recent' || value === 'tree') sessionLayout = value; }" />
  </div>
  </VPopover>
</template>

<style scoped>
.session-controls {
  display: grid;
  gap: var(--vr-space-1);
  width: min(300px, calc(100vw - 32px));
}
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
.filter-options { display: grid; gap: var(--vr-space-1); }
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
.save {
  grid-template-columns: minmax(0, 1fr) auto;
}
.hint {
  margin: 0;
  color: var(--vr-color-text-muted);
}
</style>
