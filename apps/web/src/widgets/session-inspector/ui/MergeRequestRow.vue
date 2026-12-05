<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { ExternalLink, GitPullRequest } from '../../../shared/ui/icons';
import { VButton, VTag, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { useScope, visibleInterval } from '../../../shared/lib/scope';
import { openUrl } from '../../../shared/api/connectors/api';
import { knownMr, lookupMr, mrLookupFailed, numberLabel, pipelineLabel, pipelineTone } from '../../../entities/merge-request';
import { requestCreate } from '../../../features/git-step';

const POLL_MS = 30_000;
const props = defineProps<{ path: string; branch: string; name: string; canCreate?: boolean }>();
const scope = useScope();

const looked = shallowRef(false);
const mr = computed(() => knownMr(props.path, props.branch));
const failed = computed(() => looked.value && !mr.value && mrLookupFailed(props.path, props.branch));
const state = computed(() => (mr.value ? (mr.value.state === 'open' && mr.value.draft ? 'draft' : mr.value.state) : 'open'));
const stateSeverity = computed(() => (state.value === 'merged' ? 'info' : state.value === 'closed' ? 'danger' : 'secondary'));

watch(
  () => [props.path, props.branch] as const,
  async ([path, branch]) => {
    looked.value = false;
    await lookupMr(path, branch);
    if (path === props.path && branch === props.branch) looked.value = true;
  },
  { immediate: true },
);

visibleInterval(scope, POLL_MS, () => void lookupMr(props.path, props.branch, true));
</script>

<template>
  <div class="entry" data-testid="inspector-mrs-entry" :data-project="name">
    <div class="row">
      <span v-tooltip="path" class="grow name">{{ name }}</span>
      <VTag v-if="mr" class="end" :severity="stateSeverity" rounded :value="t(`inspector.mr.state.${state}`)" data-testid="inspector-mrs-state" />
      <span v-else-if="failed" class="end" data-testid="inspector-mrs-failed">{{ t('inspector.mr.lookupFailed') }}</span>
    </div>
    <template v-if="mr">
      <div class="row">
        <GitPullRequest class="icon" :size="13" />
        <span v-tooltip="mr.title" class="grow" data-testid="inspector-mrs-title">{{ mr.title }}</span>
        <VButton v-tooltip="mr.url" :label="numberLabel(mr)" icon-pos="right" link size="small" data-testid="inspector-mrs-browser" @click="openUrl(mr.url)">
          <template #icon><ExternalLink :size="11" /></template>
        </VButton>
      </div>
      <div v-if="mr.pipeline !== 'none'" class="row" data-testid="inspector-mrs-pipeline">
        <span class="icon dot" :data-tone="pipelineTone(mr.pipeline)" aria-hidden="true" />
        <span class="grow">{{ pipelineLabel(mr.pipeline) }}</span>
      </div>
    </template>
    <div v-else-if="looked && !failed" class="row" data-testid="inspector-mrs-none">
      <GitPullRequest class="icon" :size="13" />
      <span class="grow">{{ t('inspector.mr.none') }}</span>
      <VButton v-if="canCreate !== undefined" v-tooltip="canCreate ? t('inspector.mr.createTitle') : t('inspector.mr.createBlocked')" :label="t('inspector.mr.create')" text size="small" :disabled="!canCreate" data-testid="inspector-mrs-create" @click="requestCreate(path)" />
    </div>
  </div>
</template>

<style scoped>
.entry {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.entry + .entry {
  padding-top: 6px;
  border-top: 1px solid var(--vr-color-border);
}

.name {
  font-family: var(--vr-font-mono);
  font-weight: 600;
}

.dot {
  width: 8px;
  height: 8px;
  margin: 0 2.5px;
  border-radius: var(--vr-radius-full);
  background: var(--vr-status-idle);
}

.dot[data-tone='success'] {
  background: var(--vr-color-success);
}

.dot[data-tone='crashed'] {
  background: var(--vr-status-crashed);
}

.dot[data-tone='running'] {
  background: var(--vr-status-running);
}
</style>
