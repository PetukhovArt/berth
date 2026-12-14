<script setup lang="ts">
import { computed, ref } from 'vue';
import { AGENT_KIND_LABEL } from '../../../entities/session';
import { activeSessionView, activeSessionViewId, removeSessionView, saveSessionView, sessionLayout, sessionQuickStatus, sessionViews, VIEW_AGENTS, VIEW_GROUPS, VIEW_ORDERS, VIEW_STATUSES, type SessionView } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import { SlidersHorizontal } from '../../../shared/ui/icons';
import { VButton, VCheckbox, VInputText, VSelect, VSelectButton, vTooltip } from '../../../shared/ui/kit';

const props = defineProps<{ projects: { id: string; name: string }[] }>();
const draft = ref<SessionView | null>(null);
const viewLabel = (view: SessionView) => view.name || t(view.id === 'projects' ? 'workbench.sessionView.byProject' : view.id === 'active' ? 'workbench.sessionView.active' : 'workbench.sessionView.recent');
const option = (value: string, label: string) => ({ value, label });
const statusOptions = computed(() => VIEW_STATUSES.map((id) => option(id, t(`workbench.sessionView.${id}`))));
const quickOptions = computed(() => [option('', t('workbench.sessionView.allStatuses')), ...statusOptions.value]);
const views = computed(() => sessionViews.value.map((view) => option(view.id, viewLabel(view))));
const groups = computed(() => VIEW_GROUPS.map((id) => option(id, t(`workbench.sessionView.${id}`))));
const orders = computed(() => VIEW_ORDERS.map((id) => option(id, t(id === 'recent' ? 'workbench.sessionView.activity' : `workbench.sessionView.${id}`))));
const agents = computed(() => [option('', t('workbench.sessionView.allAgents')), ...VIEW_AGENTS.map((id) => option(id, AGENT_KIND_LABEL[id]))]);
const projects = computed(() => [option('', t('workbench.sessionView.allProjects')), ...props.projects.map((project) => option(project.id, project.name))]);
const layouts = computed(() => [option('recent', t('workbench.sessionView.recent')), option('tree', t('workbench.sessionView.tree'))]);

function selectStatus(id: string) {
  sessionQuickStatus.value = VIEW_STATUSES.find((status) => status === id) ?? '';
}

function selectView(id: string) {
  activeSessionViewId.value = id;
  draft.value = null;
}

function edit() {
  const view = activeSessionView.value;
  draft.value = draft.value ? null : { ...view, statuses: [...view.statuses] };
}

function save() {
  if (!draft.value?.name.trim()) return;
  saveSessionView(draft.value);
  draft.value = null;
}

function remove() {
  if (!draft.value?.name) return;
  removeSessionView(draft.value.id);
  draft.value = null;
}
</script>

<template>
  <div class="session-controls" data-testid="session-view-controls">
    <div class="controls">
      <VSelect :model-value="sessionQuickStatus" :options="quickOptions" :placeholder="t('workbench.sessionView.allStatuses')" @update:model-value="selectStatus" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.status')" data-testid="session-quick-status" />
      <VSelect :model-value="activeSessionView.id" :options="views" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.savedViews')" data-testid="session-saved-view" @update:model-value="selectView" />
      <VButton v-tooltip="t('workbench.sessionView.settings')" text severity="secondary" size="small" :aria-label="t('workbench.sessionView.settings')" :aria-expanded="!!draft" data-testid="session-view-settings" @click="edit">
        <template #icon><SlidersHorizontal :size="14" /></template>
      </VButton>
    </div>
    <form v-if="draft" class="view-editor" data-testid="session-view-editor" @submit.prevent="save" @keydown.esc.stop="draft = null">
      <div class="fields">
        <label>{{ t('workbench.sessionView.groupBy') }}<VSelect v-model="draft.group" :options="groups" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.groupBy')" /></label>
        <label>{{ t('workbench.sessionView.sortBy') }}<VSelect v-model="draft.sort" :options="orders" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.sortBy')" /></label>
        <label>{{ t('workbench.sessionView.project') }}<VSelect v-model="draft.project" :options="projects" :placeholder="t('workbench.sessionView.allProjects')" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.project')" /></label>
        <label>{{ t('workbench.sessionView.agent') }}<VSelect v-model="draft.agent" :options="agents" :placeholder="t('workbench.sessionView.allAgents')" option-label="label" option-value="value" :aria-label="t('workbench.sessionView.agent')" /></label>
      </div>
      <div class="checks" role="group" :aria-label="t('workbench.sessionView.savedStatuses')">
        <VCheckbox v-for="status in statusOptions" :key="status.value" v-model="draft.statuses" :binary="false" :value="status.value" :label="status.label" />
      </div>
      <VCheckbox v-model="draft.showRecent" :label="t('workbench.sessionView.keepRecent')" />
      <div class="controls save">
        <VInputText v-model="draft.name" data-testid="session-view-name" maxlength="28" required :placeholder="t('workbench.sessionView.viewName')" :aria-label="t('workbench.sessionView.viewName')" />
        <VButton type="submit" size="small" :disabled="!draft.name.trim()" :label="t('workbench.sessionView.save')" />
      </div>
      <p class="hint">{{ t('workbench.sessionView.hint') }}</p>
      <VButton v-if="activeSessionView.name" type="button" text severity="danger" size="small" :label="t('workbench.sessionView.delete')" @click="remove" />
    </form>
    <VSelectButton v-if="activeSessionView.group === 'layout'" class="layout" :model-value="sessionLayout" :options="layouts" :label="t('workbench.sessionView.layoutLabel')" @update:model-value="(value) => { if (value === 'recent' || value === 'tree') sessionLayout = value; }" />
  </div>
</template>

<style scoped>
.session-controls {
  display: grid;
  gap: var(--vr-space-1);
  margin: 0 var(--vr-space-1) var(--vr-space-1);
}
.controls {
  display: grid;
  grid-template-columns: minmax(0, 1.12fr) minmax(0, 0.88fr) auto;
  align-items: center;
  gap: var(--vr-space-1);
}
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
.checks {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-1) var(--vr-space-2);
}
.save {
  grid-template-columns: minmax(0, 1fr) auto;
}
.hint {
  margin: 0;
  color: var(--vr-color-text-muted);
}
</style>
