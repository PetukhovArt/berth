<script setup lang="ts">
import { computed, ref, useTemplateRef, watch } from 'vue';
import WorkspaceDivider from './WorkspaceDivider.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { InboxSection, useHasInboxItems } from '../../../features/attention';
import { treeQuery } from '../../../features/work-tree';

const props = defineProps<{ label: string; inboxEnabled: boolean; projectsOpen: boolean }>();

const emit = defineEmits<{ focusSearch: [] }>();
const key = 'berth.sidebar.inbox.percent';
const stored = localStorage.getItem(key);
const clamp = (n: number) => Math.min(100, Math.max(0, Math.round(n)));
const manual = ref<number | null>(stored !== null && Number.isFinite(Number(stored)) ? clamp(Number(stored)) : null);
const measured = ref(0);
const percent = computed({ get: () => manual.value ?? measured.value, set: (value: number) => { manual.value = value; } });
watch(manual, (n) => { if (n === null) localStorage.removeItem(key); else localStorage.setItem(key, String(n)); });
const inboxItems = useHasInboxItems();
const hasInbox = computed(() => props.inboxEnabled && inboxItems.value);
const panes = useTemplateRef<HTMLElement>('panes');

const inboxPane = useTemplateRef<HTMLElement>('inboxPane');
watch(inboxPane, (el, _, onCleanup) => {
  const parent = panes.value;
  if (!el || !parent) return;
  const observer = new ResizeObserver(() => {
    const height = parent.clientHeight - (split.value?.$el.offsetHeight ?? 0);
    if (height > 0) measured.value = clamp(100 * el.offsetHeight / height);
  });
  observer.observe(el);
  observer.observe(parent);
  onCleanup(() => observer.disconnect());
}, { flush: 'post' });
const split = useTemplateRef<InstanceType<typeof WorkspaceDivider>>('split');
const workspaceMin = computed(() => props.projectsOpen && percent.value < 100 ? 'calc(58px + var(--workspace-grip-height))' : '58px');
const grid = computed(() => !hasInbox.value ? 'minmax(0, 1fr)' : manual.value === null ? `fit-content(min(40%, 14em)) auto minmax(${workspaceMin.value}, 1fr)` : `minmax(30px, ${percent.value}fr) auto minmax(${workspaceMin.value}, ${100-percent.value}fr)`);
watch(hasInbox, (visible) => {
  if (!visible && (split.value?.$el === document.activeElement || panes.value?.querySelector('#workspace-inbox')?.contains(document.activeElement))) emit('focusSearch');
}, { flush: 'sync' });
function inboxRange(grip: HTMLElement): [number, number] {
  const rect = panes.value!.getBoundingClientRect();
  return [rect.top, rect.bottom - grip.offsetHeight];
}
defineExpose({ manual });
</script>
<template>
  <div ref="panes" class="panes" :style="{ gridTemplateRows: grid }">
    <div v-if="hasInbox" ref="inboxPane" id="workspace-inbox" class="inbox pane" data-workspace-scroll="inbox"><InboxSection pinned :body-collapsed="manual === 0" :query="treeQuery" @focus-search="emit('focusSearch')"  /></div>
    <WorkspaceDivider v-if="hasInbox" ref="split" v-model="percent" @dblclick="manual = null" controls="workspace-inbox" :label="t('workbench.inboxHeight')" :range="inboxRange" data-testid="workspace-divider" />
    <section class="pane workspace-view" :aria-label="label">
      <slot :body-collapsed="hasInbox && manual === 100" />
    </section>
  </div>
</template>
<style scoped>
.panes { --workspace-grip-height: 16px; flex: 1; min-height: 0; display: grid; }
@media (pointer: coarse) { .panes { --workspace-grip-height: 24px; } }
.pane { min-height: 0; min-width: 0; overflow: auto; overscroll-behavior: contain; }
.inbox { margin-inline: var(--vr-space-1); }
.workspace-view { display: flex; flex-direction: column; overflow: hidden; }
</style>
