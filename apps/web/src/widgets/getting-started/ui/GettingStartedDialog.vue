<script setup lang="ts">
import { computed, type Component } from 'vue';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import { GitBranch, MessageSquare, Mic, Search, Smartphone, Users } from '../../../shared/ui/icons';
import { VDialog } from '../../../shared/ui/kit';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { closeGettingStarted, gettingStartedOpen, restoreGettingStartedFocus } from '../model/guide';

type ShortcutBadge = { label: string; key: string };
type GuideSection = {
  id: string;
  icon: Component;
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
    icon: GitBranch,
    title: t('workbench.gettingStarted.worktrees.title'),
    body: t('workbench.gettingStarted.worktrees.body'),
    shortcuts: badges([
      { label: t('workbench.gettingStarted.keys.newSession'), action: 'agents.newSession' },
      { label: t('workbench.gettingStarted.keys.diff'), action: 'session.view.diff' },
    ]),
  },
  {
    id: 'views',
    icon: MessageSquare,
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
    icon: Search,
    title: t('workbench.gettingStarted.search.title'),
    body: t('workbench.gettingStarted.search.body'),
    shortcuts: badges([
      { label: t('workbench.gettingStarted.keys.quickOpen'), action: 'agents.quickOpen' },
      { label: t('search.title'), action: 'search.open' },
      { label: t('workbench.gettingStarted.keys.treeFilter'), action: 'sidebar.search' },
    ]),
  },
  {
    id: 'voice',
    icon: Mic,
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
    icon: Smartphone,
    title: t('workbench.gettingStarted.phone.title'),
    body: t('workbench.gettingStarted.phone.body'),
    shortcuts: [],
  },
  {
    id: 'teamHub',
    icon: Users,
    title: t('workbench.gettingStarted.teamHub.title'),
    body: t('workbench.gettingStarted.teamHub.body'),
    shortcuts: badges([
      { label: t('commands.action.paletteOpen'), action: 'palette.open' },
    ]),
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
      <p class="lead">{{ t('workbench.gettingStarted.lead') }}</p>
      <div class="grid">
        <section
          v-for="section in sections"
          :key="section.id"
          class="card"
          :data-testid="`getting-started-${section.id}`"
        >
          <header class="head">
            <component :is="section.icon" :size="15" class="icon" aria-hidden="true" />
            <h3 class="heading">{{ section.title }}</h3>
          </header>
          <p class="text">{{ section.body }}</p>
          <div v-if="section.shortcuts.length" class="keys">
            <span v-for="shortcut in section.shortcuts" :key="`${shortcut.label}:${shortcut.key}`" class="pair">
              <span class="pair-label">{{ shortcut.label }}</span>
              <kbd class="key vr-key-hint">{{ shortcut.key }}</kbd>
            </span>
          </div>
        </section>
      </div>
    </div>
    <DialogActions cancel-testid="getting-started-close" @cancel="closeGettingStarted" />
  </VDialog>
</template>

<style scoped>
.guide {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  max-height: 68vh;
  margin-bottom: var(--vr-space-4);
  overflow-y: auto;
}

.lead {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.45;
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(16rem, 1fr));
  gap: var(--vr-space-3);
}

.card {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.head {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.icon {
  flex: none;
  color: var(--vr-color-accent);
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
  margin-top: auto;
  padding-top: var(--vr-space-1);
}

.pair {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-subtle);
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
