<script setup lang="ts">
import { useTemplateRef } from 'vue';

const props = defineProps<{ label: string; controls: string; lower?: boolean; restore?: number; range: (grip: HTMLElement) => [number, number] }>();
const emit = defineEmits<{ commit: [value: number] }>();
const percent = defineModel<number>({ required: true });
const grip = useTemplateRef<HTMLElement>('grip');
let offset = 0;
let expanded = 0;

function start(e: PointerEvent) {
  if (e.button !== 0 || !e.isPrimary || !grip.value) return;
  if (percent.value > 0) expanded = percent.value;
  offset = e.clientY - grip.value.getBoundingClientRect().top;
  grip.value.setPointerCapture(e.pointerId);
}
function set(value: number) {
  const next = Math.max(0, Math.min(100, Math.round(value)));
  percent.value = next;
  return next;
}
function move(e: PointerEvent) {
  if (!grip.value?.hasPointerCapture(e.pointerId)) return;
  const [top, bottom] = props.range(grip.value);
  if (bottom <= top) return;
  const value = (e.clientY - offset - top) * 100 / (bottom - top);
  set(props.lower ? 100 - value : value);
}
function adjust(e: KeyboardEvent) {
  const sign = props.lower ? -1 : 1;
  const next = { ArrowUp: percent.value - 5 * sign, ArrowDown: percent.value + 5 * sign, PageUp: percent.value - 20 * sign, PageDown: percent.value + 20 * sign, Home: 0, End: 100, Enter: percent.value ? 0 : expanded || props.restore || 34 }[e.key];
  if (next === undefined) return;
  e.preventDefault();
  if (percent.value > 0) expanded = percent.value;
  emit('commit', set(next));
}
</script>
<template>
  <div ref="grip" class="split" role="separator" aria-orientation="horizontal" tabindex="0"
    :aria-controls="controls" :aria-label="label" :aria-valuenow="percent" :aria-valuetext="`${percent}%`" :aria-valuemin="0" :aria-valuemax="100"
    @pointerdown="start" @pointermove="move" @lostpointercapture="emit('commit', percent)" @keydown="adjust"><span /></div>
</template>
<style scoped>
.split { display: grid; flex: none; place-items: center; position: relative; height: var(--workspace-grip-height); cursor: row-resize; touch-action: none; user-select: none; }
.split::before { content: ''; position: absolute; inset-inline: 3px; height: 1px; background: var(--vr-color-border); }
.split span { width: 26px; height: 3px; border-radius: 2px; background: var(--vr-color-text-muted); z-index: 1; }
.split:focus-visible { outline: 2px solid var(--vr-color-accent); outline-offset: -2px; }
</style>
