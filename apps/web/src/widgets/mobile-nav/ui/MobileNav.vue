<script setup lang="ts">
import { onBeforeUnmount, useTemplateRef, watch } from 'vue';
import { Eye, Inbox, SessionsIcon } from '../../../shared/ui/icons';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton } from '../../../shared/ui/kit';
import { useDock } from '../../../shared/model/dock';
import { openPhoneSection, phoneSection, type PhoneSection } from '../model/section';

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

function select(section: PhoneSection) {
  drawerOpen.value = false;
  openPhoneSection(section);
}

const ITEMS = [
  { section: 'inbox', icon: Inbox },
  { section: 'sessions', icon: SessionsIcon },
  { section: 'reviews', icon: Eye },
] as const satisfies readonly { section: PhoneSection; icon: unknown }[];
</script>

<template>
  <div class="shade" :inert="!drawerOpen" @keydown.esc.stop.prevent="drawerOpen = false" @click.self="drawerOpen = false">
    <section id="phone-navigation" ref="drawer" class="phone-drawer" role="dialog" aria-modal="true" :aria-label="t('mobile.navLabel')" tabindex="-1" data-testid="mobile-drawer"
      @touchstart.passive="swipe = $event.touches.length === 1 ? $event.touches[0] : undefined" @touchend.passive="endSwipe">
      <nav class="nav" :aria-label="t('mobile.navLabel')" data-testid="mobile-nav">
        <VButton
          v-for="item in ITEMS"
          :key="item.section"
          class="item" text severity="secondary"
          :aria-current="phoneSection === item.section ? 'page' : undefined"
          :data-testid="`mobile-nav-${item.section}`"
          @click="select(item.section)"
        >
          <component :is="item.icon" :size="21" aria-hidden="true" />
          <span class="item-label">{{ t(`mobile.section.${item.section}`) }}</span>
        </VButton>
      </nav>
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
  border-radius: 0 24px 24px 0;
  border-right: 1px solid var(--vr-color-border);
  outline: none;
  background: var(--vr-color-surface);
  transition: transform var(--vr-motion-base) var(--vr-motion-ease-emphasized);
  overflow: hidden;
  display: flex;
  flex-direction: column;
  min-height: 0;
  gap: var(--vr-space-2);
  padding: 14px 14px calc(var(--vr-safe-bottom) + 14px);
  font-family: system-ui, sans-serif;
}
@supports (backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px)) {
  .phone-drawer {
    background: color-mix(in srgb, var(--vr-color-surface) 86%, transparent);
    -webkit-backdrop-filter: blur(14px) saturate(140%);
    backdrop-filter: blur(14px) saturate(140%);
  }
}
@media (prefers-reduced-motion: reduce) {
  .shade, .phone-drawer { transition: none; }
}
.nav {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: var(--vr-space-1);
}
.nav .item {
  flex-direction: column;
  gap: 5px;
  min-width: 0;
  min-height: var(--vr-size-touch);
  padding: 6px 2px;
  border-radius: 18px;
  color: var(--vr-color-text-muted);
  font: 500 var(--vr-font-size-sm)/1.2 system-ui, sans-serif;
}
.item-label { flex: none; max-width: 100%; overflow: hidden; text-overflow: ellipsis; }
.item[aria-current] { background: var(--vr-color-nav-active); }
.item:is([aria-current], :hover, :focus-visible) :is(.item-label, svg) { color: var(--vr-color-text); }
@media (max-height: 480px) {
  .nav .item :deep(svg) { display: none; }
}
</style>
