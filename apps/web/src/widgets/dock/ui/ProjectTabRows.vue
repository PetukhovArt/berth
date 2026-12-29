<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, shallowRef, useTemplateRef, watch } from 'vue';
import type { DockviewApi, IDockviewPanel } from 'dockview-vue';
import { Plus } from '../../../shared/ui/icons';
import { t, compareText } from '../../../shared/lib/i18n/i18n';
import { useSessionDock, useBerth, worktreesOfProject, placeExternal, useExternalSessions } from '../../../entities/session';
import { startCreate } from '../../../features/new-session';
import DockTab from './DockTab.vue';
import { filePanelPath, isFilePanel } from '../../../shared/lib/markdownFiles';
import { vTooltip, VIconButton } from '../../../shared/ui/kit';

const props = defineProps<{ api: DockviewApi | null }>();

const berth = useBerth();
const external = useExternalSessions();
const dock = useSessionDock();
const panels = shallowRef<IDockviewPanel[]>([]);
const activeId = shallowRef<string | undefined>();
let subscriptions: { dispose(): void }[] = [];

function release() {
  for (const subscription of subscriptions) subscription.dispose();
  subscriptions = [];
}

watch(
  () => props.api,
  (api) => {
    release();
    if (!api) return;
    const sync = () => {
      panels.value = [...api.panels];
      activeId.value = api.activePanel?.id;
    };
    subscriptions = [api.onDidAddPanel(sync), api.onDidRemovePanel(sync), api.onDidActivePanelChange(sync), api.onDidLayoutChange(sync)];
    sync();
  },
  { immediate: true },
);

onBeforeUnmount(release);

function projectIdOf(panel: IDockviewPanel): string | undefined {
  const entities = berth?.entities.value;
  if (!entities) return undefined;
  const conversation = external?.anyByKey.value.get(panel.id);
  if (conversation) {
    const placement = placeExternal(conversation.cwd, entities);
    return placement.kind === 'loose' ? undefined : placement.projectId;
  }
  if (isFilePanel(panel.id)) return entities.worktrees.get(dock.worktreeOfFile(filePanelPath(panel.id))?.id ?? '')?.project_id;
  return undefined;
}

function projectOf(panel: IDockviewPanel): { id?: string; name: string } | null {
  const known = dock.paths.value.get(panel.id)?.project ?? berth?.entities.value.projects.get(projectIdOf(panel) ?? '');
  if (known) return { id: known.id, name: known.name };
  const project = panel.params?.project;
  const name = typeof project === 'string' ? project.split('/').pop() : undefined;
  return name ? { name } : null;
}

const rows = computed(() => {
  const byProject = new Map<string | null, { id?: string; items: IDockviewPanel[] }>();
  for (const panel of panels.value) {
    const project = projectOf(panel);
    const name = project?.name ?? null;
    const row = byProject.get(name) ?? { items: [] };
    row.id ??= project?.id;
    row.items.push(panel);
    byProject.set(name, row);
  }
  const projects = berth?.entities.value.projects;
  const pin = (id?: string) => projects?.get(id ?? '')?.pin_order ?? Infinity;
  return [...byProject.entries()]
    .sort(([a, rowA], [b, rowB]) => Number(a === null) - Number(b === null) || Math.sign(pin(rowA.id) - pin(rowB.id)) || compareText(a ?? '', b ?? ''))
    .map(([project, row]) => ({ key: project ?? '', label: project ?? t('workbench.notInProject'), projectId: row.id, items: row.items, current: row.items.some((panel) => panel.id === activeId.value) }));
});

const rowsEl = useTemplateRef<HTMLElement>('rowsEl');

function scrollRow(event: WheelEvent) {
  const items = event.currentTarget as HTMLElement;
  if (items.scrollWidth <= items.clientWidth) return;
  const delta = Math.abs(event.deltaY) > Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
  if (!delta) return;
  event.preventDefault();
  items.scrollLeft += delta;
}

watch(activeId, async () => {
  await nextTick();
  rowsEl.value?.querySelector<HTMLElement>(".item[data-active='true']")?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
});

function create(projectId: string) {
  const entities = berth?.entities.value;
  if (entities) startCreate(worktreesOfProject(entities, projectId)[0]?.id ?? null, true);
}
</script>

<template>
  <div ref="rowsEl" class="rows" data-testid="project-tab-rows">
    <div v-for="row in rows" :key="row.key" class="row" :data-current="row.current" data-testid="project-tab-row">
      <span v-tooltip="row.label" class="project" :data-label="row.label">
        <span>{{ row.label }}</span>
      </span>
      <div class="items" role="tablist" @wheel="scrollRow">
        <div v-for="panel in row.items" :key="panel.id" class="item" role="tab" tabindex="0" :aria-selected="panel.id === activeId" :data-active="panel.id === activeId" @click="panel.api.setActive()" @keydown.enter.self.prevent="panel.api.setActive()" @keydown.space.self.prevent="panel.api.setActive()">
          <DockTab :panel="panel.api" :active="panel.id === activeId" />
        </div>
        <VIconButton v-if="row.projectId" class="add" :label="t('agents.project.newSession')" data-testid="project-row-new-session" @click="create(row.projectId)">
          <template #icon><Plus :size="12" /></template>
        </VIconButton>
      </div>
    </div>
  </div>
</template>

<style scoped>
.rows {
  display: grid;
  grid-template-columns: fit-content(40%) minmax(0, 1fr);
  flex: none;
  font-size: var(--vr-font-size-xs);
  background: var(--vr-color-surface-muted);
  border-bottom: 1px solid var(--vr-color-border);
}

.row {
  display: grid;
  grid-column: 1 / -1;
  grid-template-columns: subgrid;
  min-height: 26px;
  min-width: 0;
}

.row + .row {
  border-top: 1px solid var(--vr-color-border);
}

.project {
  display: grid;
  align-items: center;
  overflow-wrap: anywhere;
  padding: 0 var(--vr-space-3);
  color: var(--vr-color-text-muted);
}

.project > span,
.project::before {
  grid-area: 1 / 1;
}

.project::before {
  content: attr(data-label);
  visibility: hidden;
  font-weight: 600;
}

.row[data-current='true'] .project {
  color: var(--vr-color-text);
  font-weight: 600;
}

.items {
  display: flex;
  min-width: 0;
  overflow-x: auto;
  scrollbar-width: none;
}

.item {
  flex: none;
  max-width: 240px;
  color: var(--vr-color-text-muted);
  cursor: pointer;
}

.item:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: -2px;
}

.item:hover {
  color: var(--vr-color-text);
  background: var(--vr-color-nav-hover);
}

.add {
  flex: none;
  width: auto;
  height: auto;
  padding: 0 var(--vr-space-3);
  border-radius: 0;
}

.item[data-active='true'] {
  color: var(--vr-color-text);
  background: var(--vr-color-surface);
}

.item[data-active='true']:not(:has(.status-dot)) {
  box-shadow: inset 0 -2px 0 var(--vr-color-accent);
}
</style>
