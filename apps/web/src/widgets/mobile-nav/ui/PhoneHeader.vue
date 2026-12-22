<script setup lang="ts">
import { computed } from 'vue';
import { Command, Plus } from '../../../shared/ui/icons';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { hostText } from '../../../shared/lib/i18n/hostText';
import { paletteOpen } from '../../../shared/lib/commands/context';
import PhoneMenuButton from '../../../shared/ui/PhoneMenuButton.vue';
import { useDock } from '../../../shared/model/dock';
import { view } from '../../../shared/model/nav';
import { isRunning, useBerth, useChannelUnread, useOpenQuestions, useSessionDock, useSessionStates } from '../../../entities/session';
import { useInbox } from '../../../features/attention';
import { startNewSession } from '../../../features/new-session';
import { ConnectorErrors, treeTab, useWorkTree } from '../../../features/work-tree';
import { VButton, VSelect, vTooltip } from '../../../shared/ui/kit';
import { openPhoneSection, phoneSection } from '../model/section';

const { t } = useI18n();
const berth = useBerth();
const { detail, activeTitle } = useDock();
const { activeSession } = useSessionDock();
const { items } = useInbox();
const { unread } = useChannelUnread();
const questions = useOpenQuestions();
const needYou = computed(() => items.value.length + questions.value.length + unread.value.length);
const { tabs, activeTab } = useWorkTree();
const lists = computed(() => [
  { value: 'inbox', label: t('mobile.section.inbox') },
  ...tabs.value.map(tab => ({ value: tab.id, label: tab.label })),
]);

function selectList(value: unknown) {
  if (value === 'inbox') return openPhoneSection('inbox');
  const tab = tabs.value.find(item => item.id === value);
  if (!tab) return;
  openPhoneSection(tab.id === 'reviews' ? 'reviews' : 'sessions');
  treeTab.value = tab.id;
}

const inDetail = computed(() => view.value.kind === 'agents' && detail.value);
const session = computed(() => (inDetail.value ? activeSession.value : undefined));
const states = useSessionStates();
const running = computed(() => [...states.value.values()].filter(isRunning).length);
const reviews = computed(() => tabs.value.find((tab) => tab.id === 'reviews')?.count ?? 0);

const offline = computed(() => {
  const connection = berth?.connection.value;
  if (!connection || connection.state === 'connected') return null;
  if (connection.state === 'incompatible') return hostText(connection.message) ?? t('agents.notices.incompatible');
  return t(`agents.notices.${connection.state}`);
});

const title = computed(() => {
  if (inDetail.value) return session.value?.name ?? activeTitle.value;
  if (phoneSection.value) return t(`mobile.section.${phoneSection.value}`);
  return view.value.kind === 'jira' ? t('shell.nav.jira') : view.value.kind === 'confluence' ? t('shell.nav.confluence') : '';
});

const summary = computed(() => {
  if (inDetail.value || (phoneSection.value === 'sessions' && activeTab.value !== 'sessions')) return '';
  switch (phoneSection.value) {
    case 'inbox': {
      const parts = [needYou.value ? t('mobile.summary.needYou', { count: needYou.value }) : '', running.value ? t('mobile.summary.running', { count: running.value }) : ''].filter(Boolean);
      return parts.length ? parts.join(' · ') : t('mobile.summary.quiet');
    }
    case 'sessions':
      return running.value ? t('mobile.summary.running', { count: running.value }) : '';
    case 'reviews':
      return reviews.value ? t('mobile.summary.reviews', { count: reviews.value }) : '';
    default:
      return '';
  }
});

const canCreate = computed(() => !inDetail.value && (phoneSection.value === 'inbox' || phoneSection.value === 'sessions') && !!berth);
</script>

<template>
  <header v-if="!session" class="phone-header" data-testid="phone-header">
    <PhoneMenuButton class="icon" />
    <div class="identity">
      <VSelect v-if="!inDetail && view.kind === 'agents'" class="title vr-title-select" data-testid="phone-header-title"
        :aria-label="t('workbench.workspaceView')" :model-value="phoneSection === 'inbox' ? 'inbox' : activeTab"
        :options="lists" option-label="label" option-value="value" @update:model-value="selectList" />
      <h1 v-else class="title vr-truncate" data-testid="phone-header-title">{{ title }}</h1>
      <p v-if="offline" class="sub vr-truncate" data-tone="offline" role="status" data-testid="phone-header-connection">{{ offline }}</p>
      <p v-else-if="summary" class="sub vr-truncate" data-testid="phone-header-summary">{{ summary }}</p>
    </div>
    <ConnectorErrors />
    <VButton v-tooltip="t('mobile.commands')" class="icon" text severity="secondary" :aria-pressed="paletteOpen" :aria-label="t('mobile.commands')" data-testid="phone-header-commands" @click="paletteOpen = !paletteOpen">
      <template #icon><Command :size="16" /></template>
    </VButton>
    <VButton v-if="canCreate" v-tooltip="t('agents.newSession.action')" class="icon" severity="secondary" :aria-label="t('agents.newSession.action')" data-testid="phone-header-new" @click="startNewSession()">
      <template #icon><Plus :size="20" /></template>
    </VButton>
  </header>
</template>

<style scoped>
.phone-header {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-2);
  min-height: 3.5rem;
  padding: var(--vr-space-2) var(--vr-page-gutter);
  background: var(--vr-color-canvas);
  padding-inline: var(--vr-space-4);
}

.identity {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  text-align: center;
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-lg);
  font-weight: 600;
  line-height: 1.25;
}

.identity .title {
  align-self: center;
  max-width: 100%;
}

.sub {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.sub[data-tone='offline'] {
  color: var(--vr-status-limit);
}

.phone-header .icon {
  border-radius: 50%;
  color: var(--vr-color-text);
  background: var(--vr-phone-control);
  box-shadow: var(--vr-phone-shadow);
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  padding: 0;
}

.icon[aria-pressed='true'] {
  color: var(--vr-color-text);
  background: var(--vr-color-nav-active);
}

</style>
