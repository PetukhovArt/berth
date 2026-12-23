<script setup lang="ts">
import { computed, nextTick, shallowRef, useId, useTemplateRef, watch } from 'vue';
import { invoke, isDesktop } from '../../../bridge';
import { addProject, useAction } from '../../../entities/session';
import { fsListDirs } from '../../../shared/api/fs';
import { t } from '../../../shared/lib/i18n/i18n';
import { ArrowUp, Folder, Search } from '../../../shared/ui/icons';
import { VButton, VDialog, VInputText, VMessage, VRowButton } from '../../../shared/ui/kit';

const props = defineProps<{ workspaceId: string; hint?: string }>();
const emit = defineEmits<{ close: []; added: [] }>();
const path = shallowRef('~/');
const browsing = shallowRef(false);
const validationId = useId();
const refusedPath = shallowRef<string | null>(null);
const folders = shallowRef<string[]>([]);
const pathInput = useTemplateRef<{ $el: HTMLInputElement }>('pathInput');
const folderList = useTemplateRef<HTMLElement>('folderList');
const { error, busy, run, clear } = useAction();

function normalizePath(value: string) {
  const clean = value.trim().replace(/^"(.*)"$|^'(.*)'$/, '$1$2');
  if (/^\\(?!\\)/.test(clean)) return clean;
  return clean === '~' ? '~/' : clean.replace(/\\/g, '/');
}

function absoluteRoot(value: string) {
  return value.match(/^(?:~\/|[a-z]:\/|\/\/[^/]+\/[^/]+(?:\/|$)|\/(?!\/))/i)?.[0] ?? '';
}

const target = computed(() => normalizePath(path.value));
const absolute = computed(() => !!absoluteRoot(target.value));
const invalidPath = computed(() => !!target.value && !absolute.value);
const split = computed(() => {
  if (!absolute.value) return { base: '', query: '' };
  const slash = target.value.lastIndexOf('/');
  if (target.value.startsWith('//') && absoluteRoot(target.value) === target.value) {
    return { base: target.value.endsWith('/') ? target.value : target.value + '/', query: '' };
  }
  return slash < 0
    ? { base: '', query: target.value }
    : { base: target.value.slice(0, slash + 1), query: target.value.slice(slash + 1) };
});
const parent = computed(() => {
  const base = split.value.base;
  const root = absoluteRoot(base);
  if (!root || base === root) return '';
  return base.slice(0, base.lastIndexOf('/', base.length - 2) + 1);
});
const suggestions = computed(() => {
  const query = split.value.query.toLowerCase();
  return folders.value.filter((folder) => (!folder.startsWith('.') || query.startsWith('.')) && folder.toLowerCase().includes(query)).slice(0, 40);
});
const canAdd = computed(() => absolute.value && !busy.value);
const canCreateMissing = computed(() => !!error.value && refusedPath.value === target.value && /не существует|не найден|not exist|no such|not found/i.test(error.value));

watch(() => split.value.base, (root, _, onCleanup) => {
  folders.value = [];
  if (!root) return;
  let active = true;
  onCleanup(() => { active = false; clearTimeout(timer); });
  const timer = setTimeout(() => {
    void fsListDirs(root).then((names) => { if (active) folders.value = names; }).catch(() => undefined);
  }, 100);
}, { immediate: true });

watch(target, () => {
  if (error.value) clear();
});

function focusPath() {
  const input = pathInput.value?.$el;
  if (!input) return;
  input.focus();
  input.setSelectionRange(input.value.length, input.value.length);
}

function pastePath(event: ClipboardEvent) {
  const pasted = normalizePath(event.clipboardData?.getData('text/plain') ?? '');
  if (!absoluteRoot(pasted) && !pasted.startsWith('/') && !/^(?:[a-z]:|\\)/i.test(pasted)) return;
  event.preventDefault();
  void goTo(pasted);
}

async function goTo(folder: string) {
  path.value = folder;
  await nextTick();
  focusPath();
}

async function browse() {
  if (busy.value) return;
  browsing.value = true;
  try {
    await run(async () => {
      const folder = await invoke<string | null>('pick_project_folder');
      if (folder !== null) await goTo(folder);
    });
  } finally {
    browsing.value = false;
  }
}

function focusFolder(event: KeyboardEvent, direction: 1 | -1) {
  const buttons = [...(folderList.value?.querySelectorAll<HTMLButtonElement>('button') ?? [])];
  if (!buttons.length) return;
  const current = buttons.findIndex((button) => button === event.target);
  const next = current + direction;
  if (next >= buttons.length) return;
  event.preventDefault();
  if (next < 0) focusPath();
  else buttons[next]?.focus();
}

async function submit(createMissing = false) {
  if (!canAdd.value) return;
  const submitted = target.value;
  refusedPath.value = submitted;
  if (await run(() => addProject(props.workspaceId, { path: submitted, name: null, createMissing }))) emit('added');
}
</script>

<template>
  <VDialog modal :visible="true" :header="t('agents.project.add')" :closable="!busy" :close-on-escape="!busy" data-testid="project-add-dialog" @show="focusPath" @update:visible="visible => { if (!visible && !busy) emit('close'); }">
    <form class="picker" @submit.prevent="submit()">
      <span v-if="hint" class="hint" data-testid="project-add-hint">{{ hint }}</span>
      <div class="path" :class="{ desktop: isDesktop }">
        <Search :size="16" aria-hidden="true" />
        <VInputText ref="pathInput" v-model="path" :placeholder="t('agents.project.path')" :aria-label="t('agents.project.pathAria')" :aria-invalid="invalidPath || undefined" :aria-describedby="invalidPath ? validationId : undefined" data-testid="project-path-input" @paste="pastePath" @keydown.down="focusFolder($event, 1)" />
        <VButton v-if="isDesktop" type="button" :label="t('agents.project.browse')" size="small" severity="secondary" :disabled="busy" :loading="browsing" data-testid="project-browse" @click="browse" />
        <VButton type="submit" :label="t('agents.project.addSubmit')" size="small" :disabled="!canAdd" :loading="busy && !browsing" data-testid="project-add-submit" />
      </div>
      <div v-if="parent || suggestions.length" ref="folderList" class="folders" role="group" :aria-label="t('agents.project.folderSuggestions')" data-testid="project-folder-list" @keydown.down="focusFolder($event, 1)" @keydown.up="focusFolder($event, -1)">
        <VRowButton v-if="parent" density="compact" data-testid="project-folder-parent" @click="goTo(parent)">
          <template #leading><ArrowUp :size="14" aria-hidden="true" /></template>
          {{ t('agents.project.parentFolder') }}
        </VRowButton>
        <VRowButton v-for="name in suggestions" :key="name" density="compact" data-testid="project-folder-option" @click="goTo(split.base + name + '/')">
          <template #leading><Folder :size="14" aria-hidden="true" /></template>
          {{ name }}
        </VRowButton>
      </div>
      <span v-if="invalidPath" :id="validationId" class="hint" data-testid="project-path-validation">{{ t('agents.project.absolutePath') }}</span>
      <span v-else class="hint">{{ t('agents.project.addFolderHint') }}</span>
      <VMessage v-if="error" severity="error" data-testid="project-error">{{ error }}</VMessage>
      <VButton v-if="canCreateMissing" type="button" :label="t('agents.project.createAndAdd')" size="small" severity="secondary" :disabled="busy" data-testid="project-create-missing" @click="submit(true)" />
    </form>
  </VDialog>
</template>

<style scoped>
.picker {
  display: grid;
  gap: var(--vr-space-2);
}
.path {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--vr-space-2);
}
.path.desktop {
  grid-template-columns: auto minmax(0, 1fr) auto auto;
}
.path :deep(input) {
  min-width: 0;
}
.folders {
  max-height: 38vh;
  overflow-y: auto;
  padding: var(--vr-space-1);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}
.hint {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}
</style>
