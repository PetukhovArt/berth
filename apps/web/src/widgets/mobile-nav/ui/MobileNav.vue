<script setup lang="ts">
import { Eye, Inbox, Plus, Settings, SquareTerminal } from '../../../shared/ui/icons';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VDialog, VRowButton } from '../../../shared/ui/kit';
import { useDock } from '../../../shared/model/dock';
import { startNewSession } from '../../../features/new-session';
import { openPhoneSection, phoneSection, type PhoneSection } from '../model/section';

const { t } = useI18n();
defineProps<{ ready: boolean }>();
const { drawerOpen } = useDock();

function select(section: PhoneSection) {
  drawerOpen.value = false;
  openPhoneSection(section);
}

function create() {
  drawerOpen.value = false;
  startNewSession();
}

const ITEMS = [
  { section: 'inbox', icon: Inbox },
  { section: 'sessions', icon: SquareTerminal },
  { section: 'reviews', icon: Eye },
  { section: 'settings', icon: Settings },
] as const satisfies readonly { section: PhoneSection; icon: unknown }[];
</script>

<template>
  <VDialog v-model:visible="drawerOpen" class="phone-drawer" header="Berth" position="left" modal dismissable-mask :draggable="false" :pt="{ content: { class: 'phone-drawer-body' } }" data-testid="mobile-drawer">
    <VRowButton v-if="ready" class="item" data-testid="mobile-new-session" @click="create">
      <template #leading><Plus :size="20" /></template>
      {{ t('agents.newSession.action') }}
    </VRowButton>
    <slot v-if="ready" />
    <nav class="nav" :aria-label="t('mobile.navLabel')" data-testid="mobile-nav">
      <VRowButton
        v-for="item in ITEMS"
        :key="item.section"
        class="item"
        :active="phoneSection === item.section"
        :aria-current="phoneSection === item.section ? 'page' : undefined"
        :data-testid="`mobile-nav-${item.section}`"
        @click="select(item.section)"
      >
        <template #leading><component :is="item.icon" :size="19" /></template>
        {{ t(`mobile.section.${item.section}`) }}
      </VRowButton>
    </nav>
  </VDialog>
</template>

<style scoped>
:global(.p-dialog-mask .p-dialog.p-component.phone-drawer) {
  --vr-size-row-touch: var(--vr-size-touch);
  --vr-size-icon-touch: var(--vr-size-touch);
  --vr-row-min: var(--vr-size-touch);
  --vr-size-control: var(--vr-size-touch);
  --vr-size-row: var(--vr-size-touch);
  width: min(88vw, 390px) !important;
  border-radius: 0 20px 20px 0;
  overflow: hidden;
}
:global(.phone-drawer .phone-drawer-body) {
  display: flex;
  flex-direction: column;
  min-height: 0;
  gap: var(--vr-space-2);
  padding: 0 var(--vr-space-3) var(--vr-space-2);
}
.nav {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  padding-top: var(--vr-space-2);
  border-top: 1px solid var(--vr-color-border);
}
.item { min-height: var(--vr-size-touch); }
@media (max-height: 460px) {
  :global(.phone-drawer .phone-drawer-body .sessions) { min-height: 110px; }
}
</style>
