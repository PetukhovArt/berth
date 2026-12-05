<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { Eye, GitBranch, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VMessage, VTag, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { describeError, folderOfWorktree, makeWritable, primaryWrite, refreshReadProjects, refreshWorkspaceWorktrees, useWorkspaceWorktrees, type RefreshedProject, type WorkspaceWorktreeEntry } from '../../../entities/session';
import InspectorSection from './InspectorSection.vue';

const SHORT_HEAD = 7;

const props = defineProps<{ worktreeId: string; refreshKey?: unknown }>();

const folders = useWorkspaceWorktrees();
watch(
  () => [props.worktreeId, props.refreshKey],
  () => void refreshWorkspaceWorktrees(),
);
const folder = computed(() => {
  const found = folderOfWorktree(folders.value, props.worktreeId);
  return found && primaryWrite(found)?.worktree === props.worktreeId ? found : undefined;
});
const hasRead = computed(() => folder.value?.entries.some((entry) => entry.mode === 'read') ?? false);

const busy = shallowRef<string | null>(null);
const refreshing = shallowRef(false);
const done = shallowRef<string[]>([]);
const error = shallowRef<string | null>(null);

watch(
  () => folder.value?.id,
  () => {
    done.value = [];
    error.value = null;
  },
);

const short = (head: string | null) => head?.slice(0, SHORT_HEAD) ?? '';
const at = (entry: WorkspaceWorktreeEntry) => [entry.mode === 'write' ? folder.value?.branch : entry.base, short(entry.head)].filter(Boolean).join(' @ ');

function refreshedLine(project: RefreshedProject): string {
  if (project.error) return `${project.name}: ${project.error}`;
  if (project.dirty) return t('inspector.projects.kept', { name: project.name });
  return project.moved ? t('inspector.projects.moved', { name: project.name, head: short(project.head) }) : t('inspector.projects.current', { name: project.name });
}

async function promote(entry: WorkspaceWorktreeEntry) {
  const target = folder.value;
  if (!target || busy.value) return;
  busy.value = entry.project;
  error.value = null;
  done.value = [];
  try {
    const warnings = await makeWritable(target.id, entry.project);
    done.value = [t('inspector.projects.madeWritable', { name: entry.name, branch: target.branch }), ...warnings];
  } catch (failure) {
    error.value = describeError(failure);
  } finally {
    busy.value = null;
  }
}

async function refresh() {
  const target = folder.value;
  if (!target || refreshing.value) return;
  refreshing.value = true;
  error.value = null;
  done.value = [];
  try {
    done.value = (await refreshReadProjects(target.id)).map(refreshedLine);
  } catch (failure) {
    error.value = describeError(failure);
  } finally {
    refreshing.value = false;
  }
}
</script>

<template>
  <InspectorSection v-if="folder" :title="t('inspector.projects.title')" :meta="String(folder.entries.length)" testid="inspector-projects">
    <template v-if="hasRead" #action>
      <VButton v-tooltip="t('inspector.projects.refresh')" text severity="secondary" size="small" :aria-label="t('inspector.projects.refresh')" :loading="refreshing" data-testid="inspector-projects-refresh" @click="refresh">
        <template #icon><RefreshCw :size="13" /></template>
      </VButton>
    </template>
    <div v-for="entry in folder.entries" :key="entry.project" class="entry" :data-mode="entry.mode" :data-testid="`inspector-project-${entry.name}`">
      <div class="row">
        <GitBranch v-if="entry.mode === 'write'" class="icon" :size="13" />
        <Eye v-else class="icon" :size="13" />
        <span v-tooltip="entry.path" class="grow name">{{ entry.name }}</span>
        <VButton
          v-if="entry.mode === 'read'"
          v-tooltip="t('inspector.projects.makeWritableTitle')"
          :label="busy === entry.project ? t('inspector.projects.making') : t('inspector.projects.makeWritable')"
          link
          size="small"
          :disabled="busy !== null"
          data-testid="inspector-project-make-writable"
          @click="promote(entry)"
        />
        <VTag class="end" severity="secondary" rounded :value="t(`inspector.projects.mode.${entry.mode}`)" data-testid="inspector-project-mode" />
      </div>
      <p class="note at">
        <span class="head">{{ at(entry) }}</span>
        <span v-if="entry.dirty"> · {{ t('inspector.projects.dirty') }}</span>
      </p>
    </div>
    <VMessage v-if="error" severity="error" size="small" data-testid="inspector-projects-error">{{ error }}</VMessage>
    <VMessage v-else-if="done.length" severity="info" size="small" data-testid="inspector-projects-done">
      <span v-for="line in done" :key="line" class="line">{{ line }}</span>
    </VMessage>
  </InspectorSection>
</template>

<style scoped>
.entry {
  display: flex;
  flex-direction: column;
}

.name {
  font-family: var(--vr-font-mono);
}

.at {
  padding-inline-start: 21px;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.head {
  font-family: var(--vr-font-mono);
}

.line {
  display: block;
}
</style>
