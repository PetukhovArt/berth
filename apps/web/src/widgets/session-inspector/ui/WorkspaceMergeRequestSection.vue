<script setup lang="ts">
import { computed } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { useConnectors } from '../../../shared/api/connectors/api';
import { knownMr } from '../../../entities/merge-request';
import { useBerth, type Worktree } from '../../../entities/session';
import { useCanCreate } from '../../../features/git-step';
import InspectorSection from './InspectorSection.vue';
import MergeRequestRow from './MergeRequestRow.vue';

const props = defineProps<{ worktrees: Worktree[]; own: Worktree; refreshKey?: unknown }>();
const berth = useBerth();

const { connectors } = useConnectors();
const hasForge = computed(() => connectors.value.some((connector) => connector.kind === 'github' || connector.kind === 'gitlab'));
const canCreate = useCanCreate(
  () => props.own.path,
  () => [props.own.branch, props.refreshKey],
);
const merged = computed(() => props.worktrees.filter((worktree) => knownMr(worktree.path, worktree.branch)?.state === 'merged').length);
const nameOf = (worktree: Worktree) => berth?.entities.value.projects.get(worktree.project_id)?.name ?? worktree.path;
</script>

<template>
  <InspectorSection v-if="hasForge" :title="t('inspector.mr.titleMany')" :meta="t('inspector.mr.merged', { merged, total: worktrees.length })" testid="inspector-mrs">
    <MergeRequestRow v-for="worktree in worktrees" :key="worktree.id" :path="worktree.path" :branch="worktree.branch" :name="nameOf(worktree)" :can-create="worktree.id === own.id ? Boolean(canCreate) : undefined" />
  </InspectorSection>
</template>
