<script setup lang="ts">
import { computed } from 'vue';
import { Layers } from '../../../shared/ui/icons';
import { vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { folderOfWorktree, useWorkspaceWorktrees } from '../../../entities/session';

const props = defineProps<{ worktreeId: string }>();

const folders = useWorkspaceWorktrees();
const others = computed(() => folderOfWorktree(folders.value, props.worktreeId)?.entries.filter((entry) => entry.worktree !== props.worktreeId) ?? []);
const label = computed(() => t('inspector.projects.mark', { names: others.value.map((entry) => t('inspector.projects.markEntry', { name: entry.name, mode: t(`inspector.projects.mode.${entry.mode}`) })).join(', ') }));
</script>

<template>
  <span v-if="others.length" v-tooltip="label" class="mark" role="img" :aria-label="label" data-testid="worktree-workspace-mark"><Layers :size="12" />+{{ others.length }}</span>
</template>

<style scoped>
.mark {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 2px;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}
</style>
