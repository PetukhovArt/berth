<script setup lang="ts">
import { onBeforeUnmount, useTemplateRef, watch } from 'vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';
import { WorkspaceSwitcher } from '../../../features/manage-workspace';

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
  <div class="mobile-nav-shade" :inert="!drawerOpen" @keydown.esc.stop.prevent="drawerOpen = false" @click.self="drawerOpen = false">
    <section id="phone-navigation" ref="drawer" class="phone-drawer" role="dialog" aria-modal="true" :aria-label="t('mobile.navLabel')" tabindex="-1" data-testid="mobile-drawer"
      @touchstart.passive="swipe = $event.touches.length === 1 ? $event.touches[0] : undefined" @touchend.passive="endSwipe">
      <template v-if="ready">
        <WorkspaceSwitcher in-drawer />
        <slot />
      </template>
    </section>
  </div>
</template>

<style scoped>
.mobile-nav-shade {
  position: absolute;
  inset: 0;
  z-index: 100;
  contain: strict;
  background: var(--vr-overlay);
  transition: opacity var(--vr-motion-overlay-in) var(--vr-motion-ease-standard);
}
.mobile-nav-shade[inert] { opacity: 0; pointer-events: none; transition-duration: var(--vr-motion-overlay-out); }
.mobile-nav-shade[inert] .phone-drawer { transform: translateX(-100%); transition-duration: var(--vr-motion-overlay-out); }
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
  border-inline-end: 1px solid var(--vr-color-border-strong);
  box-shadow: 8px 0 36px var(--vr-overlay);
  outline: none;
  background: var(--vr-color-surface);
  transition: transform var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized);
  overflow: hidden;
  display: flex;
  flex-direction: column;
  min-height: 0;
  gap: var(--vr-space-2);
  padding: 12px 12px calc(var(--vr-safe-bottom) + 12px);
  font-family: var(--vr-font-family);
}
@supports (backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px)) {
  .phone-drawer {
    background:
      linear-gradient(145deg, var(--vr-phone-control), transparent 32%, transparent 76%, var(--vr-phone-control)),
      color-mix(in srgb, var(--vr-color-surface) 48%, transparent);
    -webkit-backdrop-filter: blur(15px) saturate(175%);
    backdrop-filter: blur(15px) saturate(175%);
  }
}
:global(.vr-reduce-motion .mobile-nav-shade),
:global(.vr-reduce-motion .mobile-nav-shade .phone-drawer) { transition-property: none; }
@media (prefers-reduced-motion: reduce) {
  .mobile-nav-shade, .phone-drawer { transition-property: none; }
}
</style>
