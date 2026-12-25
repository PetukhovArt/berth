<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef, watch } from 'vue';
import { ChevronRight, Ellipsis, MessageSquare, Plus, SquareTerminal, Users } from '../../../shared/ui/icons';
import { useIsPhone, VBadge, VButton, VCheckbox, VContextMenu, VInputText, VMessage, VRowButton, vTooltip, VIconButton } from '../../../shared/ui/kit';
import SectionToggle from '../../../shared/ui/SectionToggle.vue';
import ConfirmPopover from '../../../shared/ui/ConfirmPopover.vue';
import { createChannel, deleteChannel, describeError, dismissLocalChannelsNotice, getAgentChannelKeys, isActive, leaveChannel, openChannel, openLocalChannel, useBerth, useChannels, useHubAdmin, useLocalChannels, useMay, useOpenQuestions, type ChannelSummary } from '../../../entities/session';
import { useDock } from '../../../shared/model/dock';
import { t } from '../../../shared/lib/i18n/i18n';
import { matchesWords } from '../../../shared/lib/fuzzy';
import { useSettings } from '../../../shared/config/settings/store';

const props = withDefaults(defineProps<{ query?: string; standalone?: boolean }>(), { query: '' });

const channels = useChannels();
const { values: settings } = useSettings();
const filtering = computed(() => props.query.trim().length > 0);
const berth = useBerth();
const questions = useOpenQuestions();
const { shown: dockShown, activeKey } = useDock();
const { state } = useHubAdmin();
const onHub = computed(() => state.value === 'member' || state.value === 'admin' || state.value === 'local');
const teamChannels = computed(() => (onHub.value ? channels.value : []));
const activeAgents = computed<{ id: string; worktree_id: string }[]>((previous) => {
  const agents = berth?.entities.value.agents;
  const active = agents ? [...agents.values()].filter(isActive).map(({ id, worktree_id }) => ({ id, worktree_id })) : [];
  return previous?.length === active.length && previous.every((agent, index) => {
    const next = active[index];
    return agent.id === next?.id && agent.worktree_id === next?.worktree_id;
  }) ? previous : active;
});
const agentChannelKeys = shallowRef<Record<string, string>>({});
watch([teamChannels, activeAgents], async ([listedChannels, agents], _, onCleanup) => {
  if (!listedChannels.length || !agents.length) {
    agentChannelKeys.value = {};
    return;
  }
  let current = true;
  onCleanup(() => { current = false; });
  const keys = await getAgentChannelKeys(agents.map(({ id }) => id)).catch(() => ({}));
  if (current) agentChannelKeys.value = keys;
}, { immediate: true });
const activeKeys = computed(() => new Set(activeAgents.value.map(({ id }) => agentChannelKeys.value[id])));
const CHANNEL_PANEL = 'channel:';
const openKeys = computed(() => new Set([...dockShown.value, activeKey.value].flatMap((id) => (id?.startsWith(CHANNEL_PANEL) ? [id.slice(CHANNEL_PANEL.length)] : []))));
const asking = computed(() => new Set(questions.value.map((question) => question.channel)));
const listed = (channel: ChannelSummary) => channel.shared || channel.people_wrote || channel.unread > 0 || asking.value.has(channel.key) || openKeys.value.has(channel.key) || activeKeys.value.has(channel.key);
const all = shallowRef(false);
const relevant = computed(() => teamChannels.value.filter(listed));
const hidden = computed(() => (filtering.value ? 0 : teamChannels.value.length - relevant.value.length));
const shown = computed(() => (filtering.value ? teamChannels.value.filter((channel) => matchesWords(props.query, channel.key)) : all.value ? teamChannels.value : relevant.value));
const phone = useIsPhone();
const { channels: localChannels, notice } = useLocalChannels();
const localExpanded = shallowRef(false);
const localOpen = computed(() => localExpanded.value || filtering.value);
const localShown = computed(() => (filtering.value ? localChannels.value.filter((channel) => matchesWords(props.query, channel.key)) : localChannels.value));
const LOCAL_PANEL = 'channel-local:';
const activeLocal = computed(() => (activeKey.value?.startsWith(LOCAL_PANEL) ? activeKey.value.slice(LOCAL_PANEL.length) : null));

function showLocal() {
  expanded.value = true;
  localExpanded.value = true;
}

function toggleLocal() {
  if (!filtering.value) localExpanded.value = !localExpanded.value;
}
const isAdmin = computed(() => state.value === 'admin');
const mayDelete = useMay('channels.delete');

const menu = useTemplateRef<InstanceType<typeof VContextMenu>>('menu');
const confirm = useTemplateRef<InstanceType<typeof ConfirmPopover>>('confirm');
const target = shallowRef<ChannelSummary | null>(null);
const anchor = shallowRef<HTMLElement | null>(null);
const removing = shallowRef(false);
const rowError = shallowRef<string | null>(null);

const canDelete = (channel: ChannelSummary) => channel.mine || mayDelete.value.ok;
const hasActions = (channel: ChannelSummary) => !channel.shared || canDelete(channel);

const menuItems = computed(() => {
  const channel = target.value;
  if (!channel) return [];
  return [
    ...(channel.shared ? [] : [{ key: 'leave', label: t('attention.channels.leave'), command: () => void leave(channel) }]),
    ...(canDelete(channel) ? [{ key: 'delete', label: t('attention.channels.delete'), command: () => setTimeout(() => confirm.value?.show(anchor.value), 0) }] : []),
  ];
});

function showMenu(event: MouseEvent, channel: ChannelSummary) {
  target.value = channel;
  anchor.value = event.currentTarget instanceof HTMLElement ? event.currentTarget : null;
  rowError.value = null;
  menu.value?.show(event);
}

async function leave(channel: ChannelSummary) {
  try {
    await leaveChannel(channel.key);
  } catch (e) {
    rowError.value = describeError(e);
  }
}

async function remove() {
  const channel = target.value;
  if (!channel || removing.value) return;
  removing.value = true;
  try {
    await deleteChannel(channel.key);
  } catch (e) {
    rowError.value = describeError(e);
  } finally {
    removing.value = false;
    confirm.value?.hide();
  }
}

const expanded = shallowRef(true);
const open = computed(() => expanded.value || filtering.value);

function toggle() {
  if (!filtering.value) expanded.value = !expanded.value;
}
const form = shallowRef(false);
const name = shallowRef('');
const shared = shallowRef(false);
const saving = shallowRef(false);
const error = shallowRef<string | null>(null);
const nameInput = useTemplateRef<{ $el: HTMLElement }>('nameInput');

async function startForm() {
  expanded.value = true;
  form.value = true;
  name.value = '';
  shared.value = isAdmin.value;
  error.value = null;
  await nextTick();
  nameInput.value?.$el.focus();
}

async function create() {
  const key = name.value.trim();
  if (!key || saving.value) return;
  saving.value = true;
  error.value = null;
  try {
    await createChannel(key, shared.value && isAdmin.value);
    form.value = false;
  } catch (e) {
    error.value = describeError(e);
  } finally {
    saving.value = false;
  }
}
</script>

<template>
  <section v-if="settings['daemon.channels'] && (onHub || localChannels.length) && (!filtering || shown.length || localShown.length)" class="channels" :aria-label="t('attention.channels.title')" data-testid="channels-section">
    <div class="head">
      <SectionToggle :label="t('attention.channels.title')" :expanded="open" :aria-disabled="filtering" :aria-label="t('attention.channels.toggle')" data-testid="channels-toggle" @click="toggle">
        <VBadge v-if="shown.length" :value="shown.length" severity="secondary" size="small" />
      </SectionToggle>
      <VIconButton v-if="onHub" :label="t('attention.channels.add')" data-testid="channels-add" @click="startForm">
        <template #icon><Plus :size="phone ? 16 : 14" /></template>
      </VIconButton>
    </div>
    <template v-if="open">
      <form v-if="form && onHub" class="form" data-testid="channels-form" @submit.prevent="create">
        <VInputText ref="nameInput" v-model="name" autocomplete="off" :aria-label="t('attention.channels.name')" :placeholder="t('attention.channels.namePlaceholder')" :disabled="saving" data-testid="channels-name" @keydown.esc="form = false" />
        <VCheckbox v-if="isAdmin" v-model="shared" v-tooltip="t('attention.channels.sharedHint')" :label="t('attention.channels.shared')" :disabled="saving" data-testid="channels-shared" />
        <VMessage v-if="error" severity="error" data-testid="channels-error">{{ error }}</VMessage>
        <div class="actions">
          <VButton type="submit" :label="t('attention.channels.create')" size="small" :loading="saving" :disabled="!name.trim() || saving" data-testid="channels-create" />
          <VButton :label="t('common.cancel')" size="small" severity="secondary" text :disabled="saving" data-testid="channels-cancel" @click="form = false" />
        </div>
      </form>
      <VMessage v-if="notice && !filtering" class="notice" severity="info" data-testid="channels-local-notice">
        <span>{{ t('attention.channels.local.notice', { hub: notice, count: localChannels.length }) }}</span>
        <span class="notice-actions">
          <VButton v-if="!phone" link size="small" :label="t('attention.channels.local.show')" data-testid="channels-local-notice-show" @click="showLocal" />
          <VButton text size="small" severity="secondary" :label="t('attention.channels.local.dismiss')" data-testid="channels-local-notice-dismiss" @click="dismissLocalChannelsNotice" />
        </span>
      </VMessage>
      <VMessage v-if="rowError" class="row-error" severity="error" data-testid="channels-row-error">{{ rowError }}</VMessage>
      <div v-for="channel in shown" :key="channel.key" class="item vr-reveal-host">
        <VRowButton v-tooltip="channel.shared ? `${channel.key} · ${t('attention.channels.sharedHint')}` : channel.key" :data-testid="`channel-row-${channel.key}`" @click="openChannel(channel.key)">
          <template #leading>
            <Users v-if="channel.shared" :size="phone ? 16 : 14" class="row-icon" />
            <MessageSquare v-else :size="phone ? 16 : 14" class="row-icon" />
          </template>
          <span :class="{ unread: channel.unread > 0 }"># {{ channel.key }}</span>
          <template v-if="channel.unread > 0" #trailing><VBadge class="badge" :value="channel.unread" severity="secondary" size="small" /></template>
        </VRowButton>
        <VIconButton v-if="hasActions(channel)" class="more vr-reveal" :label="t('attention.channels.actions')" aria-haspopup="menu" :data-testid="`channel-menu-${channel.key}`" @click="showMenu($event, channel)">
          <template #icon><Ellipsis :size="phone ? 16 : 14" /></template>
        </VIconButton>
      </div>
      <VRowButton v-if="hidden > 0" class="rest" density="compact" :aria-expanded="all" data-testid="channels-rest" @click="all = !all">
        {{ all ? t('attention.channels.fewer') : t('attention.channels.more', { count: hidden }) }}
      </VRowButton>
      <template v-if="localShown.length">
        <VRowButton v-tooltip="t('attention.channels.local.hint')" class="local-toggle" density="compact" :aria-expanded="localOpen" :aria-disabled="filtering" data-testid="channels-local-toggle" @click="toggleLocal">
          <template #leading>
            <ChevronRight :size="12" class="chevron vr-chevron" />
            <SquareTerminal :size="14" class="row-icon" />
          </template>
          {{ t('attention.channels.local.title') }}
          <template #trailing><span class="local-count">{{ localShown.length }}</span></template>
        </VRowButton>
        <template v-if="localOpen">
          <VRowButton v-for="channel in localShown" :key="channel.key" v-tooltip="channel.key" class="local-row" :depth="1" :active="activeLocal === channel.key" :data-testid="`channel-local-row-${channel.key}`" @click="openLocalChannel(channel.key)">
            <template #leading><MessageSquare :size="14" class="row-icon" /></template>
            # {{ channel.key }}
          </VRowButton>
        </template>
      </template>
    </template>
    <VContextMenu ref="menu" :model="menuItems">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" :data-testid="`channel-menu-${item.key}`">{{ item.label }}</a>
      </template>
    </VContextMenu>
    <ConfirmPopover ref="confirm" :question="t('attention.channels.deleteQuestion', { key: target?.key ?? '' })" :busy="removing" testid="channel-delete-confirm" @confirm="remove" />
  </section>
  <p v-else-if="standalone" role="status" class="channel-empty">{{ t('workbench.focus.noChannels') }}</p>
</template>

<style scoped>
.channel-empty { margin: var(--vr-space-2); color: var(--vr-color-text-muted); }
.channels {
  margin-bottom: var(--vr-space-2);
}

.head {
  display: flex;
  align-items: center;
  gap: var(--vr-space-1);
  height: 28px;
}

.chevron {
  flex: none;
  width: 10px;
  height: 10px;
  color: var(--vr-color-text-subtle);
  transition: transform var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2);
  margin: 0 var(--vr-space-1) var(--vr-space-2);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.actions {
  display: flex;
  gap: var(--vr-space-1);
}

.item {
  position: relative;
}

.more {
  position: absolute;
  top: 3px;
  right: var(--vr-space-1);
}

.item:hover .badge {
  visibility: hidden;
}

.notice {
  margin: 2px var(--vr-space-2) 6px;
}

.notice-actions {
  display: flex;
  gap: var(--vr-space-1);
  margin-top: var(--vr-space-1);
}

.local-toggle {
  color: var(--vr-color-text-muted);
}

.local-toggle .chevron {
  display: block;
  margin-right: var(--vr-space-1);
}

.local-toggle[aria-disabled='true'] {
  cursor: default;
}

.local-toggle[aria-expanded='true'] .chevron {
  transform: rotate(90deg);
}

.local-count {
  font-size: var(--vr-font-size-2xs);
}

.local-row {
  color: var(--vr-color-text-muted);
}

.row-error {
  padding: 0 var(--vr-space-2) var(--vr-space-1);
}

.row-icon {
  color: var(--vr-color-text-muted);
}

.unread {
  font-weight: 600;
}

.rest {
  color: var(--vr-color-text-subtle);
}

:root[data-vr-viewport='phone'] .head {
  min-height: var(--vr-size-touch);
  height: auto;
}

:root[data-vr-viewport='phone'] .head > button {
  min-width: var(--vr-size-touch);
  min-height: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .item > .row-button,
:root[data-vr-viewport='phone'] .local-row,
:root[data-vr-viewport='phone'] .local-toggle,
:root[data-vr-viewport='phone'] .rest {
  min-height: var(--vr-size-touch);
  border-radius: 16px;
}

:root[data-vr-viewport='phone'] .item:has(.more) > .row-button {
  padding-inline-end: calc(var(--vr-size-touch) + var(--vr-space-1));
}

:root[data-vr-viewport='phone'] .more {
  top: 50%;
  transform: translateY(-50%);
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  opacity: 1;
}
</style>
