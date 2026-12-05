<script setup lang="ts">
import { computed } from 'vue';
import type { OrgChange, OrgNames, OrgProposal } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Network, X } from '../../../shared/ui/icons';
import { VButton, VCheckbox, VMessage, VSelect, VTag, vTooltip } from '../../../shared/ui/kit';

const props = defineProps<{
  proposal: OrgProposal;
  proposals: OrgProposal[];
  names: OrgNames;
  ticked: ReadonlySet<number>;
  author: (id: string) => string;
  refusal: string | null;
  busy: boolean;
  failure: string | null;
  applied: { count: number; at: number } | null;
  phone?: boolean;
}>();
const emit = defineEmits<{ tick: [index: number, on: boolean]; pick: [id: string]; apply: [asProposed: boolean]; close: [] }>();
const { t, formatDate, formatTime } = useI18n();

function linkKind(read: boolean, work: boolean): string {
  if (work) return t('rules.link.readWork');
  return read ? t('rules.link.read') : t('rules.proposals.change.noAccess');
}

function lineOf(change: OrgChange): string {
  const { workspace, project, linkOf } = props.names;
  if ('SaveWorkspace' in change) {
    const { id, name, slug } = change.SaveWorkspace;
    return id === null ? t('rules.proposals.change.addWorkspace', { name, slug }) : t('rules.proposals.change.saveWorkspace', { before: workspace(id), name, slug });
  }
  if ('AssignProject' in change) {
    const { workspace: target } = change.AssignProject;
    const shown = project(change.AssignProject.project);
    return target === null ? t('rules.proposals.change.takeOut', { project: shown }) : t('rules.proposals.change.move', { project: shown, workspace: workspace(target) });
  }
  if ('Link' in change) {
    const { provider, consumer, read, work } = change.Link;
    return t('rules.proposals.change.link', { provider: workspace(provider), consumer: workspace(consumer), kind: linkKind(read, work) });
  }
  if ('Unlink' in change) {
    const { provider, consumer } = change.Unlink;
    const before = linkOf(provider, consumer);
    const kind = before ? linkKind(true, before.work) : null;
    const params = { provider: workspace(provider), consumer: workspace(consumer) };
    return kind ? t('rules.proposals.change.unlinkKind', { ...params, kind }) : t('rules.proposals.change.unlink', params);
  }
  if ('RemoveWorkspace' in change) return t('rules.proposals.change.removeWorkspace', { name: workspace(change.RemoveWorkspace.id) });
  if ('ClaimNamespace' in change) return t('rules.proposals.change.claim', { namespace: change.ClaimNamespace.namespace });
  return t('rules.proposals.change.release', { namespace: change.ReleaseNamespace.namespace });
}

const lines = computed(() => props.proposal.changes.map(lineOf));
const readOnly = computed(() => props.refusal !== null || props.applied !== null);
const count = computed(() => props.ticked.size);
const all = computed(() => count.value === props.proposal.changes.length);
const choices = computed(() =>
  props.proposals.map((each) => ({ value: each.id, label: t('rules.proposals.option', { author: props.author(each.author), date: formatDate(each.created_at, { dateStyle: 'medium' }), count: each.changes.length }) })),
);
</script>

<template>
  <section class="proposal" :class="{ phone }" data-testid="org-proposal">
    <header class="head">
      <div class="title-row">
        <Network :size="14" class="icon" />
        <h2 class="name">{{ t('rules.proposals.title') }}</h2>
        <VButton v-if="!phone" v-tooltip="t('rules.proposals.close')" text severity="secondary" size="small" :aria-label="t('rules.proposals.close')" data-testid="org-proposal-close" @click="emit('close')">
          <template #icon><X :size="14" /></template>
        </VButton>
      </div>
      <div class="meta">
        <span>{{ t('rules.proposals.from', { author: author(proposal.author), date: formatDate(proposal.created_at, { dateStyle: 'medium' }) }) }}</span>
        <VTag :value="t('rules.proposals.changes', { count: proposal.changes.length })" />
      </div>
      <VSelect
        v-if="proposals.length > 1 && !applied"
        :model-value="proposal.id"
        :options="choices"
        option-label="label"
        option-value="value"
        :aria-label="t('rules.proposals.pick')"
        data-testid="org-proposal-pick"
        @update:model-value="emit('pick', $event)"
      />
    </header>
    <div class="body">
      <VMessage v-if="applied" severity="success" size="small" data-testid="org-proposal-applied">
        {{ t('rules.proposals.applied', { count: applied.count, total: proposal.changes.length, time: formatTime(applied.at) }) }}
      </VMessage>
      <VMessage v-else-if="refusal" severity="secondary" size="small" data-testid="org-proposal-refusal">{{ refusal }}</VMessage>
      <VMessage v-if="failure" severity="error" size="small" data-testid="org-proposal-failed">{{ t('rules.proposals.failed', { message: failure }) }}</VMessage>
      <ul class="changes">
        <li v-for="(line, index) in lines" :key="index" class="change" data-testid="org-proposal-change">
          <VCheckbox :model-value="ticked.has(index)" :label="line" :disabled="readOnly || busy" @update:model-value="emit('tick', index, $event === true)" />
        </li>
      </ul>
      <p v-if="!readOnly" class="subtle">{{ t('rules.proposals.hint') }}</p>
      <p v-if="phone" class="subtle">{{ t('rules.proposals.phoneNote') }}</p>
    </div>
    <footer v-if="!readOnly" class="foot">
      <VButton
        :label="all ? t('rules.proposals.applyAll') : t('rules.proposals.applyTicked', { count })"
        size="small"
        :loading="busy"
        :disabled="count === 0"
        data-testid="org-proposal-apply"
        @click="emit('apply', all)"
      />
      <VButton v-if="!all" :label="t('rules.proposals.applyAll')" severity="secondary" size="small" :disabled="busy" data-testid="org-proposal-apply-all" @click="emit('apply', true)" />
      <span class="spacer" />
      <VButton v-if="phone" :label="t('rules.proposals.close')" text severity="secondary" size="small" data-testid="org-proposal-close" @click="emit('close')" />
    </footer>
    <footer v-else-if="phone" class="foot">
      <span class="spacer" />
      <VButton :label="t('rules.proposals.close')" text severity="secondary" size="small" data-testid="org-proposal-close" @click="emit('close')" />
    </footer>
  </section>
</template>

<style scoped>
.proposal {
  display: flex;
  flex-direction: column;
  min-height: 0;
  background: var(--vr-color-surface);
}

.head {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: 6px;
  padding: 10px 8px 10px var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
}

.title-row {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-height: 28px;
}

.icon {
  flex: none;
  color: var(--vr-status-running);
}

.name {
  flex: 1;
  margin: 0;
  overflow: hidden;
  font-size: var(--vr-font-size-label);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}

.body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-height: 0;
  overflow: auto;
  padding: var(--vr-space-3) var(--vr-space-4);
}

.changes {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 0;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  list-style: none;
}

.change {
  display: flex;
  align-items: center;
  min-height: 36px;
  padding: 4px 10px;
  font-size: var(--vr-font-size-sm);
}

.change + .change {
  border-top: 1px solid var(--vr-color-border);
}

.phone .change {
  min-height: 44px;
}

.subtle {
  margin: 0;
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-xs);
}

.foot {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2) var(--vr-space-4);
  border-top: 1px solid var(--vr-color-border);
}

.spacer {
  flex: 1;
}
</style>
