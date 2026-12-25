<script setup lang="ts">
import { nextTick, onBeforeUnmount, useId, watch } from 'vue';
import { X } from './icons';
import { VDialog, VIconButton } from './kit';
import { t } from '../lib/i18n/i18n';

defineProps<{ label: string; title?: string; subtitle?: string; closeTestid?: string; noGrabber?: boolean }>();
const visible = defineModel<boolean>({ required: true });
const sheetId = useId();
const FLOATING_OVERLAY_SELECTOR = '.p-menu-overlay, .p-popover, .p-select-overlay, .p-multiselect-overlay, .p-contextmenu';

function onWindowKeydown(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.defaultPrevented || !visible.value) return;
  if (document.querySelector(FLOATING_OVERLAY_SELECTOR)) return;
  const sheets = document.querySelectorAll<HTMLElement>('.p-dialog-mask .p-dialog.phone-sheet');
  const top = sheets[sheets.length - 1];
  if (!top || top.dataset.sheetId !== sheetId) return;
  event.preventDefault();
  event.stopPropagation();
  visible.value = false;
}

watch(visible, (open) => {
  if (open) window.addEventListener('keydown', onWindowKeydown);
  else window.removeEventListener('keydown', onWindowKeydown);
}, { immediate: true });

onBeforeUnmount(() => window.removeEventListener('keydown', onWindowKeydown));

function onShow() {
  void nextTick(() => {
    const masks = document.querySelectorAll<HTMLElement>('.p-dialog-mask .p-dialog.phone-sheet');
    const sheet = masks[masks.length - 1];
    if (!sheet || sheet.contains(document.activeElement)) return;
    const target = sheet.querySelector<HTMLElement>('input:not([disabled]), textarea:not([disabled]), button:not([disabled]), [tabindex]:not([tabindex="-1"])') ?? sheet;
    if (target === sheet && !sheet.hasAttribute('tabindex')) sheet.setAttribute('tabindex', '-1');
    target.focus({ preventScroll: true });
  });
}
</script>

<template>
  <VDialog v-model:visible="visible" class="phone-sheet vr-mobile-surface" position="bottom" modal dismissable-mask
    :close-on-escape="false" :draggable="false" :show-header="false" :aria-label="label" :data-sheet-id="sheetId" @show="onShow">
    <div v-if="!noGrabber" class="sheet-grabber" aria-hidden="true" />
    <div v-if="title" class="sheet-header">
      <div class="sheet-heading">
        <span class="sheet-title vr-truncate">{{ title }}</span>
        <span v-if="subtitle" class="sheet-subtitle">{{ subtitle }}</span>
      </div>
      <div class="sheet-header-actions">
        <slot name="header-actions" />
        <VIconButton class="sheet-close vr-mobile-pill" :label="t('common.close')" :data-testid="closeTestid" @click="visible = false">
          <template #icon><X :size="18" aria-hidden="true" /></template>
        </VIconButton>
      </div>
    </div>
    <slot />
  </VDialog>
</template>

<style scoped>
:global(.p-dialog-mask .p-dialog.p-component.phone-sheet) {
  --vr-size-control: calc(var(--vr-size-touch) + var(--vr-space-1));
  --vr-size-row-touch: var(--vr-size-control);
  --vr-size-row: var(--vr-size-control);
  display: flex;
  flex-direction: column;
  width: 100% !important;
  max-width: 26rem !important;
  height: auto !important;
  max-height: calc(var(--vr-app-height, 100dvh) - var(--vr-safe-top) - var(--vr-safe-bottom) - var(--vr-space-6)) !important;
  margin: 0 auto !important;
  overflow: hidden;
  border-radius: 28px !important;
  padding: 0;
}
:global(.phone-sheet:not(.model-sheet) .p-dialog-content) {
  display: flex;
  flex-direction: column;
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: var(--vr-space-2) var(--vr-space-4) var(--vr-space-4);
}
:global(.phone-sheet:not(.model-sheet) .p-dialog-content > :not(.sheet-grabber)) {
  width: 100%;
  max-width: none;
  box-sizing: border-box;
}
:global(.phone-sheet .p-menu) { width: 100%; border: none; background: none; }
:global(.phone-sheet .p-menu-item-link),
:global(.phone-sheet .p-dialog-content button) { min-height: var(--vr-size-control); }
:global(.phone-sheet .p-dialog-content :is(button.p-button-icon-only, button:has(> svg:only-child), button:has(> span:only-child > svg:only-child))) { min-width: var(--vr-size-control); }
.sheet-grabber {
  flex: none;
  width: 36px;
  height: 5px;
  margin: var(--vr-space-1) auto var(--vr-space-2);
  border-radius: var(--vr-radius-full);
  background: color-mix(in srgb, var(--vr-color-text) 32%, transparent);
}
.sheet-header {
  display: flex;
  flex: none;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-2);
  padding: 0 0 var(--vr-space-2);
}
.sheet-heading {
  display: grid;
  flex: 1 1 auto;
  gap: 2px;
  min-width: 0;
}
.sheet-title {
  min-width: 0;
  font-size: var(--vr-font-size-title);
  font-weight: 600;
  color: var(--vr-color-text);
}
.sheet-subtitle {
  min-width: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}
.sheet-header-actions {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-1);
}
.sheet-close {
  flex: none;
  width: var(--vr-size-control);
  height: var(--vr-size-control);
  min-width: var(--vr-size-control);
  min-height: var(--vr-size-control);
  padding: 0;
}
</style>
