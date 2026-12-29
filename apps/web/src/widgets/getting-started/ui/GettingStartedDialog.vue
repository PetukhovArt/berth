<script setup lang="ts">
import { computed } from 'vue';
import { VDialog } from '../../../shared/ui/kit';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { closeGettingStarted, gettingStartedOpen, restoreGettingStartedFocus } from '../model/guide';

type ShortcutBadge = { label: string; key: string };
type GuideSection = {
  id: string;
  title: string;
  body: string;
  shortcuts: readonly ShortcutBadge[];
};

const { t } = useI18n();

function badges(entries: readonly { label: string; action: string }[]): ShortcutBadge[] {
  return entries
    .map(({ label, action }) => ({ label, key: shortcutLabel(action) }))
    .filter((entry) => entry.key.length > 0);
}

const sections = computed<readonly GuideSection[]>(() => [
  {
    id: 'worktrees',
    title: t('workbench.gettingStarted.worktrees.title'),
    body: t('workbench.gettingStarted.worktrees.body'),
    shortcuts: badges([
      { label: t('workbench.gettingStarted.keys.newSession'), action: 'agents.newSession' },
      { label: t('workbench.gettingStarted.keys.diff'), action: 'session.view.diff' },
    ]),
  },
  {
    id: 'views',
    title: t('workbench.gettingStarted.views.title'),
    body: t('workbench.gettingStarted.views.body'),
    shortcuts: badges([
      { label: t('agents.sessionView.chat'), action: 'session.view.chat' },
      { label: t('agents.sessionView.channel'), action: 'session.view.channel' },
      { label: t('agents.sessionView.terminal'), action: 'session.view.terminal' },
      { label: t('workbench.gettingStarted.keys.inboxNext'), action: 'inbox.nextWaiting' },
    ]),
  },
  {
    id: 'search',
    title: t('workbench.gettingStarted.search.title'),
    body: t('workbench.gettingStarted.search.body'),
    shortcuts: badges([
      { label: t('workbench.gettingStarted.keys.quickOpen'), action: 'agents.quickOpen' },
      { label: t('search.title'), action: 'search.open' },
      { label: t('commands.action.paletteOpen'), action: 'palette.open' },
      { label: t('workbench.gettingStarted.keys.treeFilter'), action: 'sidebar.search' },
    ]),
  },
  {
    id: 'voice',
    title: t('workbench.gettingStarted.voice.title'),
    body: t('workbench.gettingStarted.voice.body'),
    shortcuts: badges([
      { label: t('workbench.gettingStarted.keys.dictate'), action: 'voice.pushToTalk' },
      { label: t('workbench.gettingStarted.keys.voiceChat'), action: 'voice.chatMode' },
      { label: t('workbench.gettingStarted.keys.mute'), action: 'voice.mute' },
    ]),
  },
  {
    id: 'phone',
    title: t('workbench.gettingStarted.phone.title'),
    body: t('workbench.gettingStarted.phone.body'),
    shortcuts: [],
  },
  {
    id: 'teamHub',
    title: t('workbench.gettingStarted.teamHub.title'),
    body: t('workbench.gettingStarted.teamHub.body'),
    shortcuts: [],
  },
]);

function onVisible(visible: boolean) {
  if (!visible) closeGettingStarted();
}
</script>

<template>
  <VDialog
    :visible="gettingStartedOpen"
    modal
    :header="t('workbench.gettingStarted.title')"
    :draggable="false"
    :style="{ width: 'min(42rem, 94vw)' }"
    data-testid="getting-started-dialog"
    @update:visible="onVisible"
    @after-hide="restoreGettingStartedFocus"
  >
    <div class="guide">
      <section
        v-for="section in sections"
        :key="section.id"
        class="section"
        :data-testid="`getting-started-${section.id}`"
      >
        <h3 class="heading">{{ section.title }}</h3>
        <p class="text">{{ section.body }}</p>
        <div v-if="section.shortcuts.length" class="keys vr-key-hint">
          <span v-for="shortcut in section.shortcuts" :key="`${shortcut.label}:${shortcut.key}`" class="pair">
            <span class="pair-label">{{ shortcut.label }}</span>
            <kbd class="key">{{ shortcut.key }}</kbd>
          </span>
        </div>
      </section>
    </div>
  </VDialog>
</template>

<style scoped>
.guide {
  max-height: 68vh;
  overflow-y: auto;
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 17rem), 1fr));
  gap: var(--vr-space-5) var(--vr-space-4);
}

.section {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 0;
}

.heading {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  color: var(--vr-color-text);
}

.text {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  line-height: 1.45;
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.keys {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-1) var(--vr-space-2);
  padding-top: var(--vr-space-1);
}

.pair {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  flex-wrap: wrap;
  overflow-wrap: anywhere;
}

.key {
  padding: 1px 5px;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
}
</style>
