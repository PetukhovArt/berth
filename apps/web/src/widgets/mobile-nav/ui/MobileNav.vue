<script setup lang="ts">
import { onBeforeUnmount, useTemplateRef, watch } from 'vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';

const { t } = useI18n();
defineProps<{ ready: boolean }>();
const { drawerOpen } = useDock();
const drawer = useTemplateRef<HTMLElement>('drawer');
let swipe: Touch | undefined;
watch(drawerOpen, (open) => {
  if (open) {
    drawer.value?.focus({ preventScroll: true });
  } else if (document.activeElement === document.body || drawer.value?.contains(document.activeElement)) {
    const buttons = document.querySelectorAll<HTMLElement>('[aria-controls="phone-navigation"]');
    Array.from(buttons).find(button => button.getClientRects().length && getComputedStyle(button).visibility === 'visible')?.focus({ preventScroll: true });
  }
}, { flush: 'post' });
onBeforeUnmount(() => { drawerOpen.value = false; });

function endSwipe(event: TouchEvent) {
  const start = swipe;
  swipe = undefined;
  const end = event.changedTouches[0];
  if (!start || !end || start.identifier !== end.identifier) return;
  const dx = start.clientX - end.clientX;
  if (dx > 60 && dx > 2 * Math.abs(end.clientY - start.clientY)) drawerOpen.value = false;
}

</script>

<template>
  <div class="shade" :inert="!drawerOpen" @keydown.esc.stop.prevent="drawerOpen = false" @click.self="drawerOpen = false">
    <section id="phone-navigation" ref="drawer" class="phone-drawer" role="dialog" aria-modal="true" :aria-label="t('mobile.navLabel')" tabindex="-1" data-testid="mobile-drawer"
      @touchstart.passive="swipe = $event.touches.length === 1 ? $event.touches[0] : undefined" @touchend.passive="endSwipe">
      <slot v-if="ready" />
    </section>
  </div>
</template>

<style scoped>
.shade {
  position: absolute;
  inset: 0;
  z-index: 100;
  contain: strict;
  background: var(--vr-overlay);
  transition: opacity var(--vr-motion-overlay-in) ease;
}
.shade[inert] { opacity: 0; }
.shade[inert] .phone-drawer { transform: translateX(-100%); }
.phone-drawer {
  --vr-size-row-touch: var(--vr-size-touch);
  --vr-size-icon-touch: var(--vr-size-touch);
  --vr-row-min: var(--vr-size-touch);
  --vr-size-control: var(--vr-size-touch);
  --vr-size-row: var(--vr-size-touch);
  box-sizing: border-box;
  width: min(89vw, 400px);
  height: 100%;
  border-radius: 0 30px 30px 0;
  border-right: 1px solid var(--vr-palette-white-a-16);
  box-shadow: inset -1px 1px 1px var(--vr-palette-white-a-16), 8px 0 36px var(--vr-overlay);
  outline: none;
  background: var(--vr-color-surface);
  transition: transform var(--vr-motion-base) var(--vr-motion-ease-emphasized);
  overflow: hidden;
  display: flex;
  flex-direction: column;
  min-height: 0;
  gap: var(--vr-space-2);
  padding: 12px 12px calc(var(--vr-safe-bottom) + 12px);
  font-family: system-ui, sans-serif;
}
@supports (backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px)) {
  .phone-drawer {
    background:
      linear-gradient(145deg, var(--vr-palette-white-a-16), transparent 32%, transparent 76%, var(--vr-palette-white-a-4)),
      color-mix(in srgb, var(--vr-color-surface) 48%, transparent);
    -webkit-backdrop-filter: blur(15px) saturate(175%);
    backdrop-filter: blur(15px) saturate(175%);
  }
}
@media (prefers-reduced-motion: reduce) {
  .shade, .phone-drawer { transition: none; }
}
</style>
