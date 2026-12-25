<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef, watch } from 'vue';
import { ChevronDown, ChevronRight, ChevronUp } from '../../../shared/ui/icons';
import { VRowButton, vTooltip } from '../../../shared/ui/kit';
import RichContent from '../../../shared/ui/rich-content/RichContent.vue';
import type { AcpDetailContent } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { withinWorktree } from '../../../shared/lib/worktreePath';
import { toolCounts, type ToolCall } from '../model/chatBlocks';
import { durationLabel } from '../model/duration';
import HistoryDetail from './HistoryDetail.vue';

const props = defineProps<{ calls: ToolCall[]; seconds: number | null; root: string | null; detailText?: (seq: number, id: string) => Promise<AcpDetailContent>; detailFocus?: string | null }>();
const emit = defineEmits<{ detailReady: [] }>();

const open = defineModel<boolean>('open', { default: false });
const groupEl = useTemplateRef<HTMLElement>('group');
const callsEl = useTemplateRef<HTMLElement>('calls');
const tall = shallowRef(false);

watch(callsEl, (element, _, onCleanup) => {
  if (!element) {
    tall.value = false;
    return;
  }
  const measure = () => {
    tall.value = element.scrollHeight >= 280;
  };
  measure();
  const observer = new ResizeObserver(measure);
  observer.observe(element);
  onCleanup(() => observer.disconnect());
}, { flush: 'post' });

async function toggleOpen(next: boolean) {
  open.value = next;
  if (!next) {
    await nextTick();
    groupEl.value?.scrollIntoView({ block: 'nearest' });
  }
}

const summary = computed(() => {
  const text = toolCounts(props.calls)
    .map(([category, count]) => t(`chat.tools.${category}`, { count }))
    .join(', ');
  return text.charAt(0).toUpperCase() + text.slice(1);
});
</script>

<template>
  <div ref="group" class="group" :data-open="open" data-testid="chat-tool-group">
    <VRowButton v-tooltip="t('chat.tools.expand')" class="head" :aria-expanded="open" data-testid="chat-tool-group-toggle" @click="toggleOpen(!open)">
      <template #leading>
        <ChevronDown v-if="open" :size="12" />
        <ChevronRight v-else :size="12" />
      </template>
      <span data-testid="chat-tool-group-summary">{{ summary }}</span>
      <template v-if="seconds !== null" #trailing>
        <span class="time">{{ durationLabel(seconds) }}</span>
      </template>
    </VRowButton>
    <ol v-if="open" ref="calls" class="calls" data-testid="chat-tool-calls">
      <li v-for="call in calls" :key="call.message.key" class="call" :data-category="call.category" :data-message-key="call.message.key" data-testid="chat-tool-call">
        <div class="row">
          <span class="name">{{ call.message.tool }}</span>
          <span v-tooltip="call.message.text" class="arg vr-truncate mono">{{ withinWorktree(call.message.text, root) }}</span>
          <span v-if="call.category === 'run' && call.message.exit !== undefined" class="exit mono" :data-failed="call.message.exit !== 0 || undefined" data-testid="chat-tool-exit">{{ t('chat.tools.exit', { code: call.message.exit }) }}</span>
        </div>
        <HistoryDetail v-if="detailText && call.message.acpDetail" class="detail" :seq="call.message.acpDetail.seq" :id="call.message.acpDetail.id" :load="detailText" :requested="detailFocus === call.message.key" @ready="emit('detailReady')">
          <template #preview>
            <RichContent v-for="detail in call.details" :key="detail.key" :markdown="detail.markdown ?? detail.text" />
          </template>
        </HistoryDetail>
        <template v-else>
          <RichContent v-for="detail in call.details" :key="detail.key" class="detail" :markdown="detail.markdown ?? detail.text" />
        </template>
      </li>
    </ol>
    <VRowButton v-if="open && tall" class="collapse-foot" data-testid="chat-tool-group-collapse" @click="toggleOpen(false)">
      <template #leading>
        <ChevronUp :size="12" />
      </template>
      <span>{{ t('chat.tools.collapse') }}</span>
    </VRowButton>
  </div>
</template>

<style scoped>
.group {
  overflow: clip;
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.head,
.collapse-foot {
  gap: var(--vr-space-2);
  min-height: max(36px, var(--vr-row-min));
  padding-block: 0;
  padding-inline: var(--vr-space-3);
  color: var(--vr-color-text-muted);
  border-radius: 0;
}

.group[data-open='true'] > .head {
  position: sticky;
  top: 0;
  z-index: 2;
  background: var(--vr-color-surface);
  border-bottom: 1px solid var(--vr-color-border);
}

.collapse-foot {
  border-top: 1px solid var(--vr-color-border);
  font-size: var(--vr-font-size-xs);
}

.time {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.calls {
  margin: 0;
  padding: 0;
  list-style: none;
}

.call + .call {
  border-top: 1px solid var(--vr-color-border);
}

.row {
  display: flex;
  align-items: center;
  gap: 10px;
  min-width: 0;
  min-height: 30px;
  padding: 0 var(--vr-space-3) 0 30px;
  font-size: var(--vr-font-size-label);
}

.name {
  flex: none;
  min-width: 40px;
  color: var(--vr-color-text-muted);
}

.arg {
  flex: 1;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text);
}

.exit {
  flex: none;
  font-size: var(--vr-font-size-2xs);
  white-space: nowrap;
  color: var(--vr-color-text-subtle);
}

.exit[data-failed] {
  color: var(--vr-color-danger);
}

.detail {
  padding: 0 var(--vr-space-3) var(--vr-space-2) 30px;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.mono {
  font-family: var(--vr-font-mono);
}
</style>
