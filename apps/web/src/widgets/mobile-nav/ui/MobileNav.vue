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

function onEscape(event: KeyboardEvent) {
  if (document.querySelector('.p-dialog-mask')) return;
  event.stopPropagation();
  event.preventDefault();
  drawerOpen.value = false;
}

</script>

<template>
  <div class="mobile-nav-shade" :inert="!drawerOpen" @keydown.esc="onEscape" @click.self="drawerOpen = false">
    <div class="mobile-nav-veil" aria-hidden="true" />
    <section id="phone-navigation" ref="drawer" class="phone-drawer" role="dialog" aria-modal="true" :aria-label="t('mobile.navLabel')" tabindex="-1" data-testid="mobile-drawer"
      @touchstart.passive="swipe = $event.touches.length === 1 ? $event.touches[0] : undefined" @touchend.passive="endSwipe">
      <slot v-if="ready" />
    </section>
  </div>
</template>

<style scoped>
.mobile-nav-shade {
  position: absolute;
  inset: 0;
  z-index: 100;
  overflow: hidden;
  background: var(--vr-mobile-scrim);
  transition: opacity var(--vr-motion-overlay-in) var(--vr-motion-ease-standard);
}
.mobile-nav-shade[inert] {
  opacity: 0;
  pointer-events: none;
  transition-duration: var(--vr-motion-overlay-out);
}
.mobile-nav-veil {
  position: absolute;
  inset: 0;
  pointer-events: none;
  background: linear-gradient(90deg, var(--vr-mobile-drawer-veil-start) 0%, var(--vr-mobile-drawer-veil-mid) 72%, var(--vr-mobile-drawer-veil-edge) 88%, transparent 100%);
  -webkit-backdrop-filter: blur(26px) saturate(140%);
  backdrop-filter: blur(26px) saturate(140%);
  -webkit-mask-image: linear-gradient(90deg, var(--vr-color-text) 0%, var(--vr-color-text) 74%, color-mix(in srgb, var(--vr-color-text) 55%, transparent) 87%, transparent 99%);
  mask-image: linear-gradient(90deg, var(--vr-color-text) 0%, var(--vr-color-text) 74%, color-mix(in srgb, var(--vr-color-text) 55%, transparent) 87%, transparent 99%);
}
.phone-drawer {
  --vr-size-row-touch: var(--vr-size-touch);
  --vr-size-icon-touch: var(--vr-size-touch);
  --vr-row-min: var(--vr-size-touch);
  --vr-size-control: var(--vr-size-touch);
  --vr-size-row: var(--vr-size-touch);
  --vr-color-text: var(--vr-mobile-drawer-text);
  position: relative;
  z-index: 1;
  box-sizing: border-box;
  width: clamp(284px, 84vw, 344px);
  height: 100%;
  border: 0;
  border-radius: 0;
  box-shadow: none;
  outline: none;
  background: transparent;
  color: var(--vr-mobile-drawer-text);
  -webkit-backdrop-filter: none;
  backdrop-filter: none;
  opacity: 1;
  transform: translateX(0);
  transition: opacity var(--vr-motion-overlay-in) var(--vr-motion-ease-standard), transform var(--vr-motion-slow) var(--vr-motion-ease-emphasized);
  overflow: hidden;
  display: flex;
  flex-direction: column;
  min-height: 0;
  gap: var(--vr-space-1);
  padding: max(var(--vr-space-2), var(--vr-safe-top)) var(--vr-space-3) 0;
  font-family: var(--vr-font-family);
}
.mobile-nav-shade[inert] .phone-drawer {
  opacity: 0;
  transform: translateX(-20px);
  transition-duration: var(--vr-motion-overlay-out);
}
@supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
  .mobile-nav-veil {
    display: none;
  }
  .phone-drawer {
    --vr-color-text: inherit;
    background: var(--vr-color-surface);
    color: inherit;
    border-inline-end: 1px solid var(--vr-color-border-strong);
  }
}
:global(.vr-reduce-motion .mobile-nav-shade),
:global(.vr-reduce-motion .mobile-nav-shade .phone-drawer) {
  transition-property: none;
}
@media (prefers-reduced-motion: reduce) {
  .mobile-nav-shade,
  .phone-drawer {
    transition-property: none;
  }
}
</style>
