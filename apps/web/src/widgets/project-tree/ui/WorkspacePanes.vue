<script setup lang="ts">
import { computed, ref, useTemplateRef, watch } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { InboxSection, useHasInboxItems } from '../../../features/attention';
import { treeQuery } from '../../../features/work-tree';

const props = defineProps<{ label: string; inboxEnabled: boolean }>();

const emit = defineEmits<{ focusSearch: [] }>();
const key = 'berth.sidebar.inbox.percent';
const stored = localStorage.getItem(key);
const clamp = (n: number) => Math.min(100, Math.max(0, Math.round(n)));
const percent = ref(stored !== null && Number.isFinite(Number(stored)) ? clamp(Number(stored)) : 34);
watch(percent, (n) => localStorage.setItem(key, String(n)));
const inboxItems = useHasInboxItems();
const hasInbox = computed(() => props.inboxEnabled && inboxItems.value);
const panes = useTemplateRef<HTMLElement>('panes');
const split = useTemplateRef<HTMLElement>('split');
const grid = computed(() => hasInbox.value ? `minmax(30px, ${percent.value}fr) 16px minmax(30px, ${100-percent.value}fr)` : 'minmax(0, 1fr)');
watch(hasInbox, (visible) => {
  if (!visible && (split.value === document.activeElement || panes.value?.querySelector('#workspace-inbox')?.contains(document.activeElement))) emit('focusSearch');
}, { flush: 'sync' });
function drag(e: PointerEvent) {
  const grip = split.value;
  const rect = panes.value?.getBoundingClientRect();
  if (rect && grip?.hasPointerCapture(e.pointerId)) percent.value = clamp((e.clientY - rect.top - grip.offsetHeight / 2) * 100 / Math.max(1, rect.height - grip.offsetHeight));
}
function adjust(e: KeyboardEvent) {
  const next = { ArrowUp: percent.value - 5, ArrowDown: percent.value + 5, PageUp: percent.value - 20, PageDown: percent.value + 20, Home: 0, End: 100 }[e.key];
  if (next === undefined) return;
  e.preventDefault();
  percent.value = clamp(next);
}
defineExpose({ percent });
</script>
<template>
  <div ref="panes" class="panes" :style="{ gridTemplateRows: grid }">
    <div v-if="hasInbox" id="workspace-inbox" class="inbox pane" data-workspace-scroll="inbox"><InboxSection pinned :body-collapsed="percent === 0" :query="treeQuery" @focus-search="emit('focusSearch')"  /></div>
    <div v-if="hasInbox" ref="split" class="split" role="separator" aria-controls="workspace-inbox" aria-orientation="horizontal"
      tabindex="0" :aria-label="t('workbench.inboxHeight')" :aria-valuenow="percent" :aria-valuemin="0" :aria-valuemax="100" data-testid="workspace-divider"
      @pointerdown="(e) => { if (e.button === 0) split?.setPointerCapture(e.pointerId) }" @pointermove="drag" @keydown="adjust"><span /></div>
    <section class="pane workspace-view" :aria-label="label">
      <slot :body-collapsed="hasInbox && percent === 100" />
    </section>
  </div>
</template>
<style scoped>
.panes { flex: 1; min-height: 0; display: grid; }
.pane { min-height: 0; min-width: 0; overflow: auto; overscroll-behavior: contain; }
.inbox { margin-inline: var(--vr-space-1); }
.workspace-view { display: flex; flex-direction: column; overflow: hidden; }
.split { display: grid; place-items: center; position: relative; cursor: row-resize; touch-action: none; user-select: none; }
.split::before { content: ''; position: absolute; inset-inline: 3px; height: 1px; background: var(--vr-color-border); }
.split span { width: 26px; height: 3px; border-radius: 2px; background: var(--vr-color-text-muted); z-index: 1; }
.split:focus-visible { outline: 2px solid var(--vr-color-accent); outline-offset: -2px; }
</style>
