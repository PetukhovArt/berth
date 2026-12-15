<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef } from 'vue';
import { VButton, VInputText, VMessage } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { useBerth, worktreesOfProject, useAction, canMove, moved, pinned, unpinned, addProject, removeProject, renameProject, setProjectPins } from '../../../entities/session';
import { openUrl } from '../../../bridge';
import { projectRepoUrl } from '../../../shared/api/fs';
import ActionMenu, { type MenuItem } from '../../../shared/ui/ActionMenu.vue';
import OrphansDialog from './OrphansDialog.vue';

const MISSING_FOLDER = /не существует|не найден|not exist|no such|not found/i;

const props = defineProps<{ projectId?: string; workspaceId?: string; bare?: boolean; hint?: string; primary?: boolean }>();
const emit = defineEmits<{ resumed: [agent: string]; create: [worktree: string]; added: [] }>();

type Mode = 'idle' | 'adding' | 'renaming' | 'removing' | 'jira';

const berth = useBerth();
const mode = shallowRef<Mode>('idle');
const path = shallowRef('');
const name = shallowRef('');
const refusedPath = shallowRef<string | null>(null);
const orphansOpen = shallowRef(false);
const jiraInput = useTemplateRef<{ $el: HTMLInputElement }>('jiraInput');
const jiraDraft = shallowRef('');
const jiraError = shallowRef<string | null>(null);
const { values, parseError, set } = useSettings();
const { error, busy, run, clear } = useAction();
const pathInput = useTemplateRef<{ $el: HTMLInputElement }>('pathInput');
const nameInput = useTemplateRef<{ $el: HTMLInputElement }>('nameInput');

const current = computed(() => (props.projectId ? berth?.entities.value.projects.get(props.projectId) : undefined));
const mainWorktree = computed(() => {
  const entities = berth?.entities.value;
  if (!entities || !props.projectId) return undefined;
  const worktrees = worktreesOfProject(entities, props.projectId);
  return worktrees.find((worktree) => worktree.is_main) ?? worktrees[0];
});

const pinItems = computed((): MenuItem[] => {
  const projects = berth?.entities.value.projects;
  const id = props.projectId;
  if (!projects || !id || !current.value) return [];
  const repo: MenuItem = { key: 'repo', label: t('agents.project.openRepo'), testid: 'project-open-repo' };
  const jira: MenuItem = { key: 'jira', label: t('settings.projectJira.action'), testid: 'project-jira-links', disabled: !!parseError.value };
  if (current.value.pin_order === null) return [repo, jira, { key: 'pin', label: t('agents.project.pin'), testid: 'project-pin' }];
  return [
    repo,
    jira,
    { key: 'unpin', label: t('agents.project.unpin'), testid: 'project-unpin' },
    { key: 'up', label: t('agents.project.moveUp'), testid: 'project-move-up', disabled: !canMove(projects, id, -1) },
    { key: 'down', label: t('agents.project.moveDown'), testid: 'project-move-down', disabled: !canMove(projects, id, 1) },
  ];
});

function pinOrder(key: string): string[] | undefined {
  const projects = berth?.entities.value.projects;
  const id = props.projectId;
  if (!projects || !id) return undefined;
  if (key === 'pin') return pinned(projects, id);
  if (key === 'unpin') return unpinned(projects, id);
  if (key === 'up') return moved(projects, id, -1);
  if (key === 'down') return moved(projects, id, 1);
  return undefined;
}

async function choosePin(key: string) {
  if (key === 'repo') return openRepo();
  if (key === 'jira') return openJira();
  const order = pinOrder(key);
  if (order) await run(() => setProjectPins(order));
}

function jiraOwner(ref: string): string | undefined {
  const wanted = ref.trim().toLowerCase();
  return [...(berth?.entities.value.projects.values() ?? [])].find((project) => project.id === ref || project.name.toLowerCase() === wanted)?.id;
}

async function openJira() {
  if (parseError.value || !props.projectId) return;
  clear();
  jiraError.value = null;
  jiraDraft.value = Object.entries(values.value['tree.jiraProjects'])
    .filter(([, ref]) => jiraOwner(ref) === props.projectId)
    .map(([key]) => key.trim().toUpperCase())
    .join(', ');
  mode.value = 'jira';
  await nextTick();
  jiraInput.value?.$el.focus();
}

function saveJira() {
  if (parseError.value || !props.projectId) return;
  const keys = [...new Set(jiraDraft.value.trim().toUpperCase().split(/[\s,;]+/).filter(Boolean))];
  const invalid = keys.find((key) => !/^[A-Z][A-Z0-9_]*$/.test(key));
  if (invalid) {
    jiraError.value = t('settings.projectJira.invalid', { key: invalid });
    return;
  }
  const currentLinks = Object.entries(values.value['tree.jiraProjects']);
  const otherLinks = currentLinks.filter(([, ref]) => jiraOwner(ref) !== props.projectId);
  const conflict = otherLinks.find(([key]) => keys.includes(key.trim().toUpperCase()));
  if (conflict) {
    jiraError.value = t('settings.projectJira.conflict', { key: conflict[0] });
    return;
  }
  const mine = keys.map((key) => [key, props.projectId ?? ''] as const);
  set('tree.jiraProjects', Object.fromEntries([...otherLinks, ...mine]));
  cancel();
}

async function openRepo() {
  const path = mainWorktree.value?.path;
  if (!path) return;
  await run(async () => {
    const url = await projectRepoUrl(path);
    if (!url) throw new Error(t('agents.project.noOrigin'));
    await openUrl(url);
  });
}

function createInMain() {
  const worktree = mainWorktree.value;
  if (worktree) emit('create', worktree.id);
}

const trimmedPath = computed(() => path.value.trim());
const canCreateMissing = computed(() => error.value !== null && refusedPath.value === trimmedPath.value && MISSING_FOLDER.test(error.value));

async function openAdd() {
  clear();
  path.value = '';
  name.value = '';
  refusedPath.value = null;
  mode.value = 'adding';
  await nextTick();
  pathInput.value?.$el.focus();
}

async function openRename() {
  clear();
  name.value = current.value?.name ?? '';
  mode.value = 'renaming';
  await nextTick();
  nameInput.value?.$el.focus();
}

defineExpose({ openAdd });

function openRemove() {
  clear();
  mode.value = 'removing';
}

function cancel() {
  clear();
  mode.value = 'idle';
}

async function submitAdd(createMissing: boolean) {
  const target = trimmedPath.value;
  const workspace = props.workspaceId;
  if (!target || !workspace || busy.value) return;
  refusedPath.value = target;
  const ok = await run(() => addProject(workspace, { path: target, name: name.value.trim() || null, createMissing }));
  if (!ok) return;
  mode.value = 'idle';
  emit('added');
}

async function submitRename() {
  const id = props.projectId;
  if (!id || busy.value) return;
  const ok = await run(() => renameProject(id, name.value.trim()));
  if (ok) mode.value = 'idle';
}

async function confirmRemove() {
  const id = props.projectId;
  if (!id) return;
  await run(() => removeProject(id));
  mode.value = 'idle';
}
</script>

<template>
  <div v-if="berth" class="actions">
    <ActionMenu
      v-if="projectId"
      testid="project-menu"
      :label="t('agents.project.actions')"
      :remove-label="t('agents.project.removeFromBerth')"
      :extra-label="t('agents.project.oldConversations')"
      extra-testid="project-menu-orphans"
      :create-label="mainWorktree ? t('agents.project.newSession') : undefined"
      :items="pinItems"
      @create="createInMain"
      @item="choosePin"
      @rename="openRename"
      @remove="openRemove"
      @extra="orphansOpen = true"
    />
    <VButton v-else-if="!bare" :label="t('agents.project.add')" size="small" :text="!primary" :severity="primary ? undefined : 'secondary'" data-testid="project-add" @click="openAdd" />
    <form v-if="mode === 'adding'" class="inline" @submit.prevent="submitAdd(false)">
      <span v-if="hint" class="hint" data-testid="project-add-hint">{{ hint }}</span>
      <VInputText ref="pathInput" v-model="path" :placeholder="t('agents.project.path')" :aria-label="t('agents.project.pathAria')" data-testid="project-path-input" @keydown.esc="cancel" />
      <VInputText v-model="name" :placeholder="t('agents.project.namePlaceholder')" :aria-label="t('agents.project.nameAria')" data-testid="project-name-input" @keydown.esc="cancel" />
      <VButton type="submit" :label="t('agents.project.addSubmit')" size="small" :disabled="!trimmedPath" :loading="busy" data-testid="project-add-submit" />
      <VButton v-if="canCreateMissing" :label="t('agents.project.createFolder')" size="small" severity="secondary" :disabled="busy" data-testid="project-create-missing" @click="submitAdd(true)" />
      <VButton :label="t('common.cancel')" size="small" text severity="secondary" @click="cancel" />
    </form>
    <form v-else-if="mode === 'renaming'" class="inline" @submit.prevent="submitRename">
      <VInputText ref="nameInput" v-model="name" :placeholder="t('agents.project.folderName')" :aria-label="t('agents.project.nameAria')" data-testid="project-name-input" @keydown.esc="cancel" />
      <span class="hint">{{ t('agents.project.renameHint') }}</span>
      <VButton type="submit" :label="t('common.save')" size="small" :loading="busy" data-testid="project-rename-submit" />
      <VButton :label="t('common.cancel')" size="small" text severity="secondary" @click="cancel" />
    </form>
    <form v-else-if="mode === 'jira'" class="inline" data-testid="project-jira-form" @submit.prevent="saveJira" @keydown.esc.stop="cancel">
      <VInputText ref="jiraInput" v-model="jiraDraft" :placeholder="t('settings.projectJira.placeholder')" :aria-label="t('settings.projectJira.action')" data-testid="project-jira-input" />
      <span class="hint">{{ t('settings.projectJira.hint') }}</span>
      <VMessage v-if="jiraError" class="error" severity="error" size="small">{{ jiraError }}</VMessage>
      <VButton type="submit" :label="t('common.save')" size="small" :disabled="!!parseError" data-testid="project-jira-save" />
      <VButton type="button" :label="t('common.cancel')" size="small" text severity="secondary" data-testid="project-jira-cancel" @click="cancel" />
    </form>
    <div v-else-if="mode === 'removing'" class="inline" role="alertdialog" :aria-label="t('agents.project.confirm')">
      <span class="hint">{{ t('agents.project.removeQuestion', { name: current?.name ?? '' }) }}</span>
      <VButton :label="t('common.remove')" size="small" severity="danger" :loading="busy" data-testid="confirm-remove" @click="confirmRemove" />
      <VButton :label="t('common.cancel')" size="small" text severity="secondary" @click="cancel" />
    </div>
    <VMessage v-if="error" class="error" severity="error" size="small" data-testid="project-error">{{ error }}</VMessage>
    <OrphansDialog v-if="orphansOpen && projectId" :project="projectId" @resumed="emit('resumed', $event)" @close="orphansOpen = false" />
  </div>
</template>

<style scoped>
.actions {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: flex-end;
  gap: var(--vr-space-1);
}

.actions:has(.inline) {
  flex: 1 0 100%;
}

.inline {
  display: flex;
  flex: 1 0 100%;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
}

.inline :deep(input) {
  flex: 1 0 100%;
  min-width: 0;
}

.hint {
  flex: 1 0 100%;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.error {
  flex: 1 0 100%;
  margin: 0;
}
</style>
