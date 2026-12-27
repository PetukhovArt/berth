<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { removeProject, renameProject, useAction, useBerth, useOpenTeamWorkspace, useOpenWorkspace } from '../../../entities/session';
import { compareText, t } from '../../../shared/lib/i18n/i18n';
import { ChevronDown, ChevronRight, FolderGit2, Plus, Trash2 } from '../../../shared/ui/icons';
import { VButton, VIconButton, VInputText, VMessage, VRowButton } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';

const props = defineProps<{ query: string }>();
const emit = defineEmits<{ add: [workspace: string]; renamed: [] }>();
const berth = useBerth();
const open = useOpenWorkspace();
const team = useOpenTeamWorkspace();
const query = computed(() => props.query.trim().toLowerCase());
const collapsed = shallowRef<string[]>([]);
const groups = computed(() => {
  const entities = berth?.entities.value;
  if (!entities) return [];
  const scope = team.value;
  const workspaces = scope ? [scope] : [...entities.workspaces.values()].filter(w => !open.value || w.id === open.value);
  const projects = [...entities.projects.values()].sort((a, b) => compareText(a.name, b.name));
  return workspaces.sort((a, b) => compareText(a.name, b.name)).flatMap(workspace => {
    const rows = projects.filter(project =>
      (scope ? scope.projects.has(project.id) : project.workspace_id === workspace.id) &&
      [workspace.name, project.name, project.repo_path].some(text => text.toLowerCase().includes(query.value)),
    );
    if (!rows.length && query.value) return [];
    return [{ ...workspace, rows, expanded: !!query.value || !collapsed.value.includes(workspace.id) }];
  });
});

function toggle(id: string) {
  collapsed.value = collapsed.value.includes(id) ? collapsed.value.filter(key => key !== id) : [...collapsed.value, id];
}

const { error, busy, run, clear } = useAction();
const selected = shallowRef('');
const project = computed(() => berth?.entities.value.projects.get(selected.value));
const name = shallowRef('');
const removing = shallowRef(false);
const visible = shallowRef(false);

function edit(id: string) {
  selected.value = id;
  name.value = project.value?.name ?? '';
  removing.value = false;
  clear();
  visible.value = true;
}

async function save() {
  const id = selected.value;
  const remove = removing.value;
  const ok = await run(() => remove ? removeProject(id) : renameProject(id, name.value.trim()));
  if (!ok) return;
  visible.value = false;
  if (!remove) emit('renamed');
}

function expand(id: string) {
  collapsed.value = collapsed.value.filter(key => key !== id);
}

defineExpose({ expand });
</script>

<template>
  <div data-testid="mobile-projects" data-focus-scroll>
    <section v-for="group in groups" :key="group.id" class="workspace" :aria-label="group.name">
      <div class="heading">
        <VRowButton class="toggle" :aria-expanded="group.expanded" :disabled="!!query" data-testid="project-workspace" @click="toggle(group.id)">
          <template v-if="!query" #leading><component :is="group.expanded ? ChevronDown : ChevronRight" :size="14" /></template>
          {{ group.name }}
          <template #trailing>{{ group.rows.length }}</template>
        </VRowButton>
        <VIconButton v-if="groups.length > 1" class="add" :label="t('mobile.addProjectTo', { name: group.name })" data-testid="project-workspace-add" @click="emit('add', group.id)">
          <template #icon><Plus :size="18" /></template>
        </VIconButton>
      </div>
      <template v-if="group.expanded">
        <p v-if="!group.rows.length" class="muted">{{ t('mobile.noProjects') }}</p>
        <VRowButton v-for="row in group.rows" :key="row.id" class="project" data-testid="mobile-project" aria-haspopup="dialog" @click="edit(row.id)">
          <template #leading><FolderGit2 :size="18" class="muted" /></template>
          <span class="name vr-truncate">{{ row.name }}</span>
          <span class="path muted vr-truncate"><bdi dir="ltr">{{ row.repo_path }}</bdi></span>
          <template #trailing><ChevronRight :size="15" class="muted" /></template>
        </VRowButton>
      </template>
    </section>
    <p v-if="!groups.length" class="muted">{{ t('common.noResults') }}</p>
    <PhoneSheet v-if="project" v-model="visible" :label="project.name" :title="project.name" :subtitle="project.repo_path" close-testid="project-close" data-testid="mobile-project-details">
      <form class="details" @submit.prevent="save">
        <template v-if="removing">
          <span role="alert">{{ t('mobile.removeProject', { name: project.name }) }}</span>
          <VButton type="submit" :label="t('agents.project.removeFromBerth')" severity="danger" :loading="busy" data-testid="confirm-remove" />
          <VButton type="button" :label="t('common.cancel')" severity="secondary" :disabled="busy" data-testid="project-cancel-remove" @click="removing = false; clear()" />
        </template>
        <template v-else>
          <label for="mobile-project-name">{{ t('agents.project.nameAria') }}</label>
          <VInputText id="mobile-project-name" v-model="name" :placeholder="t('agents.project.folderName')" data-testid="project-name-input" />
          <small>{{ t('agents.project.renameHint') }}</small>
          <VButton type="submit" :label="t('common.save')" :disabled="name.trim() === project.name" :loading="busy" data-testid="project-rename-submit" />
          <VButton type="button" text severity="danger" :disabled="busy" data-testid="project-remove" @click="removing = true; clear()">
            <Trash2 :size="16" />{{ t('agents.project.removeFromBerth') }}
          </VButton>
        </template>
        <VMessage v-if="error" severity="error" data-testid="project-error">{{ error }}</VMessage>
      </form>
    </PhoneSheet>
  </div>
</template>

<style scoped>
.workspace + .workspace { margin-top: var(--vr-space-3); }
.heading { display: flex; align-items: center; }
.heading .toggle { font-weight: 600; color: color-mix(in srgb, currentColor 76%, transparent); }
.heading .add { flex: none; min-width: var(--vr-size-touch); min-height: var(--vr-size-touch); color: inherit; }
.workspace .project { padding-block: var(--vr-space-2); gap: var(--vr-space-3); }
.name, .path { display: block; }
.name { font-size: var(--vr-font-size-sm); font-weight: 500; }
.path { direction: rtl; text-align: left; margin-top: 2px; font-size: var(--vr-font-size-xs); }
.muted { color: color-mix(in srgb, currentColor 68%, transparent); }
p { margin: var(--vr-space-1) var(--vr-space-2); font-size: var(--vr-font-size-label); }
.details { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--vr-space-2); overflow-wrap: anywhere; }
.details small { color: var(--vr-color-text-muted); margin-bottom: var(--vr-space-2); }
.details :deep(input) { width: 100%; font-size: max(16px, 1rem); }
</style>
