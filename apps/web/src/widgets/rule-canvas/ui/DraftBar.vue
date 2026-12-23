<script setup lang="ts">
import { computed, useTemplateRef } from 'vue';
import { changedOnly, type DiffLine } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Check, TriangleAlert, X } from '../../../shared/ui/icons';
import { VButton, VPopover, VTag, vTooltip } from '../../../shared/ui/kit';
import DiffLines from './DiffLines.vue';

export type DraftBarView =
  | { mode: 'draft' | 'refused'; fresh: boolean; name: string; base: string; version: string; scope: string; problems: number; blocked: string | null; message: string | null; busy: boolean; changes: DiffLine[] }
  | { mode: 'conflict'; name: string; base: string; theirs: string; time: string; opened: boolean; busy: boolean; theirChange: DiffLine[] }
  | { mode: 'published'; name: string; version: string };

const props = defineProps<{ view: DraftBarView }>();
const emit = defineEmits<{ discard: []; showDiff: []; publish: []; toggleTheirs: []; publishOver: []; showRuns: [] }>();
const { t } = useI18n();

const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const tone = computed(() => (props.view.mode === 'refused' ? 'error' : props.view.mode === 'conflict' ? 'warn' : props.view.mode === 'published' ? 'ok' : undefined));
const diff = computed(() => (props.view.mode === 'draft' || props.view.mode === 'refused' ? changedOnly(props.view.changes) : []));

function confirm() {
  popover.value?.hide();
  emit('publish');
}
</script>

<template>
  <div class="bar" :data-tone="tone" role="status" data-testid="rule-draft-bar" :data-mode="view.mode">
    <template v-if="view.mode === 'published'">
      <Check :size="14" class="mark" />
      <span class="head">{{ t('rules.edit.bar.published') }}</span>
      <span class="text">{{ t('rules.edit.bar.publishedText', { name: view.name, version: view.version }) }}</span>
      <VButton text size="small" :label="t('rules.edit.bar.showRuns')" data-testid="rule-draft-show-runs" @click="emit('showRuns')" />
    </template>
    <template v-else-if="view.mode === 'conflict'">
      <TriangleAlert :size="14" class="mark" />
      <span class="head">{{ t('rules.edit.bar.conflict') }}</span>
      <span class="text">{{ t('rules.edit.bar.conflictText', { name: view.name, base: view.base, theirs: view.theirs, time: view.time }) }}</span>
      <VButton severity="secondary" size="small" :label="view.opened ? t('rules.edit.bar.hideTheirs') : t('rules.edit.bar.showTheirs')" :aria-expanded="view.opened" data-testid="rule-draft-their-change" @click="emit('toggleTheirs')" />
      <VButton text severity="danger" size="small" :label="t('rules.edit.bar.discardMine')" :disabled="view.busy" data-testid="rule-draft-discard" @click="emit('discard')" />
      <span v-tooltip="view.opened ? undefined : t('rules.edit.bar.openFirst')">
        <VButton size="small" :label="t('rules.edit.bar.publishOver')" :disabled="!view.opened || view.busy" :loading="view.busy" data-testid="rule-draft-publish-over" @click="emit('publishOver')" />
      </span>
      <DiffLines v-if="view.opened" class="theirs" :lines="changedOnly(view.theirChange)" test-id="rule-draft-their-diff" />
    </template>
    <template v-else>
      <X v-if="view.mode === 'refused'" :size="14" class="mark" />
      <span v-else class="dot" />
      <span class="head">{{ view.mode === 'refused' ? t('rules.edit.bar.refused') : t('rules.edit.bar.unsaved') }}</span>
      <span v-if="view.message" class="text" data-testid="rule-draft-refusal">{{ view.message }}</span>
      <span v-else class="where vr-truncate">{{ view.fresh ? t('rules.edit.bar.fresh', { name: view.name }) : t('rules.edit.bar.from', { name: view.name, version: view.base }) }}</span>
      <VTag v-if="view.problems" class="problems" :value="t('rules.edit.problems', { count: view.problems })" severity="danger" data-testid="rule-draft-problems" />
      <span v-if="!view.message" class="spacer" />
      <VButton text severity="secondary" size="small" :label="t('rules.edit.bar.discard')" :disabled="view.busy" data-testid="rule-draft-discard" @click="emit('discard')" />
      <VButton severity="secondary" size="small" :label="t('rules.edit.bar.showDiff')" data-testid="rule-draft-show-diff" @click="emit('showDiff')" />
      <span v-tooltip="view.blocked ?? undefined">
        <VButton size="small" :label="t('rules.edit.bar.publish')" :disabled="view.blocked !== null || view.busy" :loading="view.busy" data-testid="rule-draft-publish" @click="popover?.toggle($event)" />
      </span>
      <VPopover ref="popover">
        <div class="publish" role="dialog" :aria-label="t('rules.edit.publish.title', { name: view.name, version: view.version })" data-testid="rule-publish-popover">
          <span class="publish-title">{{ t('rules.edit.publish.title', { name: view.name, version: view.version }) }}</span>
          <span class="publish-line">{{ view.fresh ? t('rules.edit.publish.freshLine', { version: view.version, scope: view.scope }) : t('rules.edit.publish.line', { base: view.base, version: view.version, scope: view.scope }) }}</span>
          <DiffLines :lines="diff" test-id="rule-publish-diff" />
          <div class="publish-buttons">
            <VButton text severity="secondary" size="small" :label="t('rules.edit.publish.cancel')" data-testid="rule-publish-cancel" @click="popover?.hide()" />
            <VButton size="small" :label="t('rules.edit.publish.confirm', { version: view.version })" :disabled="view.busy" data-testid="rule-publish-confirm" @click="confirm" />
          </div>
        </div>
      </VPopover>
    </template>
  </div>
</template>

<style scoped>
.bar {
  display: flex;
  flex: none;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  min-height: 40px;
  padding: 6px 12px 6px var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
  background: var(--vr-color-surface);
  font-size: var(--vr-font-size-sm);
}

.bar[data-tone='error'] {
  background: var(--vr-tint-crashed);
  box-shadow: inset 3px 0 0 var(--vr-status-crashed);
}

.bar[data-tone='warn'] {
  background: var(--vr-tint-feedback);
  box-shadow: inset 3px 0 0 var(--vr-status-feedback);
}

.bar[data-tone='ok'] {
  background: color-mix(in srgb, var(--vr-color-success) 12%, var(--vr-color-surface));
  box-shadow: inset 3px 0 0 var(--vr-color-success);
}

.bar[data-tone='error'] .mark {
  color: var(--vr-status-crashed);
}

.bar[data-tone='warn'] .mark {
  color: var(--vr-status-feedback);
}

.bar[data-tone='ok'] .mark {
  color: var(--vr-color-success);
}

.mark {
  flex: none;
}

.dot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: var(--vr-radius-full);
  background: var(--vr-status-feedback);
}

.head {
  font-weight: 600;
  white-space: nowrap;
}

.where {
  flex: 0 1 auto;
  color: var(--vr-color-text-muted);
}

.text {
  flex: 1 1 300px;
  min-width: 0;
  line-height: 1.45;
}

.spacer {
  flex: 1;
}

.problems {
  flex: none;
}

.theirs {
  flex-basis: 100%;
}

.publish {
  display: flex;
  flex-direction: column;
  gap: 10px;
  width: min(560px, 80vw);
}

.publish-title {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.publish-line {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.45;
}

.publish-buttons {
  display: flex;
  justify-content: flex-end;
  gap: var(--vr-space-2);
}
</style>
