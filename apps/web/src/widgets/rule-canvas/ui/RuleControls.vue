<script setup lang="ts">
import { computed } from 'vue';
import { changedOnly, parseDiff, shortVersion, turnedOff, type CanvasRule } from '../../../entities/rule';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Trash2 } from '../../../shared/ui/icons';
import { useIsPhone, VButton, VMessage } from '../../../shared/ui/kit';
import { useWhen } from '../lib/when';
import DiffLines from './DiffLines.vue';

const props = defineProps<{ rule: CanvasRule; answer: boolean; remove: boolean; busy: boolean; disabled?: boolean }>();
const emit = defineEmits<{ answer: [allow: boolean]; remove: [target: HTMLElement] }>();
const { t } = useI18n();
const when = useWhen();
const phone = useIsPhone();

const off = computed(() => turnedOff(props.rule));
const waiting = computed(() => props.rule.waiting);
const diff = computed(() => (waiting.value?.diff ? changedOnly(parseDiff(waiting.value.diff)) : []));
const size = computed(() => (phone.value ? undefined : 'small'));
</script>

<template>
  <div v-if="off || waiting || rule.status === 'denied' || remove" class="controls" data-testid="rule-controls">
    <VMessage v-if="off?.by === 'person'" severity="secondary" data-testid="rule-off">{{ t('rules.detail.offByPerson', { name: off.name }) }}</VMessage>
    <template v-else-if="off?.by === 'hub'">
      <VMessage severity="error" data-testid="rule-off">{{ t('rules.detail.offByHub', { reason: off.reason }) }}</VMessage>
      <p class="muted">{{ t('rules.toggle.fixFirst') }}</p>
    </template>
    <VMessage v-if="rule.status === 'denied' && !waiting" severity="error" data-testid="rule-denied">{{ t('rules.approval.denied') }}</VMessage>
    <template v-if="waiting">
      <VMessage severity="warn" data-testid="rule-waiting">
        {{ t(rule.status === 'live' ? 'rules.detail.waitingOverLive' : 'rules.detail.waitingNew', { agent: waiting.agent, version: shortVersion(waiting.version), time: when(waiting.created_at) }) }}
      </VMessage>
      <DiffLines v-if="diff.length" :lines="diff" test-id="rule-waiting-diff" />
      <div v-if="answer" class="answer">
        <VButton :size="size" :label="t('rules.approval.approve')" :loading="busy" :disabled="disabled" data-testid="rule-approve" @click="emit('answer', true)" />
        <VButton :size="size" severity="secondary" :label="t('rules.approval.reject')" :disabled="busy || disabled" data-testid="rule-reject" @click="emit('answer', false)" />
      </div>
      <p v-if="answer && !phone" class="muted">{{ t('rules.approval.supersede', { version: shortVersion(waiting.version) }) }}</p>
    </template>
    <div v-if="remove" class="remove">
      <VButton text severity="danger" size="small" :label="t('rules.remove.label')" :disabled="busy || disabled" data-testid="rule-delete" @click="emit('remove', $event.currentTarget as HTMLElement)">
        <template #icon><Trash2 :size="14" /></template>
      </VButton>
    </div>
  </div>
</template>

<style scoped>
.controls {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.answer {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.remove {
  display: flex;
  justify-content: flex-end;
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}
</style>
