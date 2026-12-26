<script setup lang="ts">
import { computed, nextTick, shallowRef, useTemplateRef, type Component } from 'vue';
import { Archive, ArrowLeftRight, Ellipsis, History, MessageSquare, Pencil, Pin, Square, SquareTerminal as TerminalSquare, Trash2, UserRound, X } from '../../../shared/ui/icons';
import { VButton, VContextMenu, VInputText, VMessage, VMiddleTruncate, VRowButton, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { primaryPressed } from '../../../shared/lib/platform';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import HarnessIcon from '../../../shared/ui/HarnessIcon.vue';
import { canContinueAsAgent, continueTerminalInDock, sessionStateOf, type ExternalSession, archiveAgent, closeTerminal, deleteAgent, endAgent, renameSession, setAgentBackend, otherBackend, useBerth, applyRouteSuggestion, entitySessionRef, useSessionDock, type SessionNode, isStopped, useAction, useHollow, StatusDot } from '../../../entities/session';
import { useProviders } from '../../../shared/api/providers';
import { MoveAgentDialog } from '../../../features/move-agent';
import { routeRuleLabel } from '../../../features/edit-router';
import { numberLabel } from '../../../entities/merge-request';
import { sessionMarkActions, toggleWorkItemPin, workItemPins } from '../../../features/work-tree';
import type { InboxItem } from '../../../shared/api/connectors/api';
import SessionLocation from './SessionLocation.vue';
import SessionDeleteConfirm from './SessionDeleteConfirm.vue';
const props = defineProps<{ session: SessionNode; active: boolean; workspace?: boolean; focus?: boolean; cursor?: boolean; mark?: string; linked?: ExternalSession; shown?: string; where?: string; ambiguous?: boolean; when?: string; background?: boolean; mr?: InboxItem; workItem?: string; coordinator?: boolean }>();
const emit = defineEmits<{ 'return-focus': []; open: [split: boolean]; 'open-conversation': [] }>();
const phone = useIsPhone();

const state = computed(() => sessionStateOf(props.session.key));
const status = computed(() => state.value?.status ?? props.session.status);
const unseen = computed(() => state.value?.unseen ?? props.session.unseen);
const alive = computed(() => state.value?.alive ?? props.session.alive);
const stopped = computed(() => isStopped(status.value, unseen.value, alive.value));
const hollow = useHollow();
const label = computed(() => t(hollow.value ? `agents.status.${hollow.value}` : stopped.value ? 'agents.status.stopped' : props.background && status.value === 'running' ? 'workbench.sessionView.background' : `agents.status.${status.value}`));
const statusSummary = computed(() => [
  label.value,
  !hollow.value && status.value === 'finished' && alive.value && t('agents.status.agentConnected'),
  !hollow.value && unseen.value && t('agents.status.unreadReply'),
  phone.value ? props.when : undefined,
].filter(Boolean).join(' · '));
const rowHint = computed(() => [props.session.name, props.where, statusSummary.value].filter(Boolean).join(' · '));
const menuLabel = computed(() => phone.value ? `${t('agents.session.actions')} · ${statusSummary.value}` : t('agents.session.actions'));

type WorkspaceStatusTone = 'running' | 'feedback' | 'unseen' | 'limit' | 'crashed' | 'neutral';
const workspaceTone = computed<WorkspaceStatusTone>(() => {
  if (hollow.value || stopped.value) return 'neutral';
  if (status.value === 'running') return 'running';
  if (status.value === 'needs_feedback') return 'feedback';
  if (status.value === 'finished' && unseen.value) return 'unseen';
  if (status.value === 'limit') return 'limit';
  if (status.value === 'terminated') return 'crashed';
  return 'neutral';
});
const workspaceLabel = computed(() => {
  switch (workspaceTone.value) {
    case 'running': return t('agents.status.running');
    case 'feedback': return t('agents.status.needs_feedback');
    case 'unseen': return t('agents.status.unseen');
    case 'limit': return t('agents.status.limit');
    case 'crashed': return t('agents.status.terminated');
    default: return '';
  }
});

type Mode = 'idle' | 'renaming' | 'confirming-delete';
type MenuAction = { key: string; label: string; command?: () => void; disabled?: boolean; testid?: string; danger?: boolean; glyph?: Component; separator?: boolean; class?: string };

const menu = useTemplateRef<InstanceType<typeof VContextMenu>>('menu');
const row = useTemplateRef<HTMLElement>('row');
const nameField = useTemplateRef<HTMLLabelElement>('nameField');
const mode = shallowRef<Mode>('idle');
const actionsOpen = shallowRef(false);
let sheetActionPicked = false;
const draft = shallowRef('');
const action = useAction();
const moving = shallowRef(false);
const dock = useSessionDock();
const suggestionText = computed(() => {
  const route = props.session.suggestion?.action;
  if (!route) return '';
  if (route.type === 'switch_model') return t('agents.route.suggestSwitch', { model: route.model ?? t('agents.route.defaultModel') });
  return t('agents.route.suggestContinue', { kind: route.model ? `${route.kind}:${route.model}` : route.kind });
});

function applySuggestion() {
  const session = props.session.ref;
  const route = props.session.suggestion?.action;
  if (!('Agent' in session) || !route) return;
  void action.run(async () => {
    const created = entitySessionRef(await applyRouteSuggestion(session.Agent, route));
    if (created) dock.openWhenListed(created);
  });
}

const movableAgent = computed(() => ('Agent' in props.session.ref ? props.session.ref.Agent : null));
const agent = computed(() => movableAgent.value ? useBerth()?.entities.value.agents.get(movableAgent.value) : undefined);
const providerMark = computed(() => props.mark ?? agent.value?.acp_provider ?? props.session.limitKind ?? props.session.kind ?? props.linked?.harness);
const providers = useProviders();
const otherSide = computed(() => agent.value ? otherBackend(agent.value, providers.value) : null);

const pinItems = computed<MenuAction[]>(() => {
  const key = props.workItem;
  return key ? [{ key: 'pin-group', label: t(workItemPins.value.includes(key) ? 'factory.group.unpin' : 'factory.group.pin'), command: () => toggleWorkItemPin(key) }] : [];
});

const menuGroups = computed<MenuAction[][]>(() => {
  const session = props.session.ref;
  const markIcons: Record<string, Component> = {
    'pin-session': Pin,
    'later-session': History,
  };
  const marks: MenuAction[] = [
    ...sessionMarkActions(props.session, props.linked).map(item => ({ ...item, glyph: markIcons[item.key] })),
    ...pinItems.value.map(item => ({ ...item, glyph: Pin })),
  ];
  const conversation: MenuAction[] = props.linked
    ? [{ key: 'conversation', label: t('workbench.external.open'), glyph: MessageSquare, command: () => emit('open-conversation') }]
    : [];
  if ('Terminal' in session) {
    const primary: MenuAction[] = [
      ...marks,
      ...conversation,
      ...(canContinueAsAgent(props.linked) ? [{ key: 'continue-as-agent', label: t('workbench.external.continueAsAgent'), glyph: MessageSquare, command: continueAsAgent, testid: 'session-continue-as-agent' }] : []),
    ];
    const manage: MenuAction[] = [{ key: 'rename', label: t('common.rename'), glyph: Pencil, command: startRename }];
    const exit: MenuAction[] = [{ key: 'close', label: t('common.close'), glyph: X, command: () => void action.run(() => closeTerminal(session.Terminal)) }];
    return [primary, manage, exit].filter(group => group.length > 0);
  }
  const primary: MenuAction[] = [
    ...marks,
    ...(phone.value ? conversation : []),
  ];
  const manage: MenuAction[] = [
    { key: 'rename', label: t('common.rename'), glyph: Pencil, command: startRename },
    ...(otherSide.value && !(phone.value && otherSide.value === 'terminal')
      ? [{
          key: 'backend',
          label: t(otherSide.value === 'terminal' ? 'agents.session.openInTerminal' : 'agents.session.backToChat'),
          glyph: otherSide.value === 'terminal' ? TerminalSquare : MessageSquare,
          command: () => void action.run(() => setAgentBackend(session.Agent, otherSide.value!)),
          testid: 'session-switch-backend',
        }]
      : []),
    { key: 'move', label: t('agents.session.move'), glyph: ArrowLeftRight, command: () => (moving.value = true) },
    { key: 'end', label: t('agents.session.end'), glyph: Square, command: () => void action.run(() => endAgent(session.Agent)) },
    { key: 'archive', label: t('agents.session.archive'), glyph: Archive, command: () => void action.run(() => archiveAgent(session.Agent)) },
  ];
  const destructive: MenuAction[] = [
    { key: 'delete', label: t('agents.session.deleteForever'), glyph: Trash2, danger: true, class: 'vr-menu-danger', command: () => (mode.value = 'confirming-delete') },
  ];
  return [primary, manage, destructive].filter(group => group.length > 0);
});

const menuItems = computed<MenuAction[]>(() => {
  const result: MenuAction[] = [];
  menuGroups.value.forEach((group, index) => {
    if (index > 0) result.push({ key: `sep-${index}`, label: '', separator: true });
    result.push(...group);
  });
  return result;
});

function continueAsAgent() {
  const session = props.session.ref;
  const linked = props.linked;
  if (!('Terminal' in session) || !linked) return;
  void action.run(() => continueTerminalInDock(session.Terminal, props.session.key, linked));
}

function showMenu(event: MouseEvent) {
  if (phone.value) {
    sheetActionPicked = false;
    actionsOpen.value = true;
    return;
  }
  menu.value?.show(event);
}

function runSheetAction(item: MenuAction) {
  if (item.disabled || !item.command) return;
  sheetActionPicked = true;
  actionsOpen.value = false;
  item.command();
}

function onActionSheetHide() {
  const picked = sheetActionPicked;
  sheetActionPicked = false;
  if (!picked) returnMenuFocus();
}

function returnMenuFocus() {
  if (phone.value) {
    void nextTick(() => {
      const target = row.value?.querySelector<HTMLElement>('.more:not(.conversation)');
      if (target) target.focus({ preventScroll: true });
      else if (props.workspace) emit('return-focus');
    });
  } else if (props.workspace) emit('return-focus');
}

function showStatusOnFocus(event: FocusEvent) {
  const button = event.currentTarget;
  if (phone.value && button instanceof HTMLElement && button.matches(':focus-visible')) button.dispatchEvent(new MouseEvent('mouseenter'));
}

function hideStatusOnBlur(event: FocusEvent) {
  if (phone.value) event.currentTarget?.dispatchEvent(new MouseEvent('mouseleave'));
}

async function startRename() {
  draft.value = props.session.name;
  action.clear();
  mode.value = 'renaming';
  if (phone.value) return;
  await nextTick();
  const element = row.value?.querySelector('input.rename');
  if (element instanceof HTMLInputElement) element.select();
}

function focusName() {
  const input = nameField.value?.control;
  if (input instanceof HTMLInputElement || input instanceof HTMLTextAreaElement) {
    input.focus({ preventScroll: true });
    input.select();
  }
}

function finishRename() {
  cancel();
  void nextTick(() => props.workspace ? emit('return-focus') : row.value?.querySelector<HTMLElement>('.more:not(.conversation)')?.focus());
}

function submitName(event: KeyboardEvent) {
  if (event.isComposing) return;
  event.preventDefault();
  void saveRename();
}

async function saveRename() {
  const name = draft.value.replace(/[\r\n]+/g, ' ').trim();
  if (!name || action.busy.value) return;
  if (name === props.session.name || await action.run(() => renameSession(props.session.ref, name))) finishRename();
}

function cancel() {
  mode.value = 'idle';
  action.clear();
}

async function confirmDelete() {
  const session = props.session.ref;
  if (!('Agent' in session)) return;
  if (await action.run(() => deleteAgent(session.Agent))) mode.value = 'idle';
}
</script>

<template>
  <div ref="row" class="session vr-reveal-host" :data-busy="action.busy.value" :data-phone="phone || undefined">
    <PhoneSheet v-if="phone && mode === 'renaming'" :model-value="true" :label="t('common.rename')" :title="t('common.rename')" close-testid="session-rename-close" :dismissable-mask="!action.busy.value" :close-on-escape="!action.busy.value" data-testid="session-rename-dialog" @show="focusName" @update:model-value="finishRename">
      <div class="rename-form">
        <label ref="nameField" class="rename-field">
          <span class="rename-label">{{ t('agents.session.newName') }}</span>
          <VInputText v-model="draft" :readonly="action.busy.value" enterkeyhint="done" data-testid="session-rename-input" @keydown.enter="submitName" />
        </label>
        <VMessage v-if="action.error.value" severity="error" data-testid="session-error">{{ action.error.value }}</VMessage>
        <div class="rename-actions">
          <VButton :label="t('common.cancel')" severity="secondary" :disabled="action.busy.value" data-testid="session-rename-cancel" @click="finishRename" />
          <VButton :label="t('common.save')" :loading="action.busy.value" :disabled="!draft.trim()" data-testid="session-rename-save" @click="saveRename" />
        </div>
      </div>
    </PhoneSheet>
    <VInputText
      v-if="!phone && mode === 'renaming'"
      v-model="draft"
      class="rename"
      :aria-label="t('agents.session.newName')"
      data-testid="session-rename-input"
      :readonly="action.busy.value"
      @keydown.enter="submitName"
      @keydown.esc.stop.prevent="finishRename"
    />
    <template v-else>
      <div class="row-line">
        <VRowButton
          :tabindex="workspace ? -1 : undefined"
          v-tooltip="{ value: rowHint, showDelay: 1000 }"
          :aria-label="phone ? rowHint : undefined"
          class="row status-host"
          :active="workspace && active"
          data-testid="session-row"
          :data-session-id="session.id"
          :data-status="hollow ? 'disconnected' : status"
          :data-unseen="!hollow && unseen"
          :data-alive="alive"
          :data-stopped="!hollow && stopped"
          :data-current="active || undefined"
          :data-linked-harness="linked?.harness"
          :data-linked-session-id="linked?.id"
          :data-linked-status="linked?.status"
          @click="emit('open', primaryPressed($event))"
          @contextmenu.prevent="showMenu"
        >
          <template #leading>
            <span class="session-marks"><StatusDot v-if="!phone && !workspace" :status="status" :unseen="unseen" :alive="alive" /><HarnessIcon v-if="providerMark" :harness="providerMark" :size="phone || workspace ? 16 : 12" /><TerminalSquare v-else-if="phone || workspace" :size="16" /></span>
          </template>
          <SessionLocation v-if="where && (!phone || ambiguous)" class="name" :name="shown ?? session.name" :where="where" :workspace="workspace" />
          <span v-else-if="phone" class="name vr-truncate">{{ shown ?? session.name }}</span>
          <VMiddleTruncate v-else class="name" :text="shown ?? session.name" />
          <template v-if="phone" #trailing>
            <UserRound v-if="coordinator" :size="12" class="role" data-testid="session-row-coordinator" />
            <span v-if="mr" class="mr" data-testid="session-row-mr">{{ numberLabel(mr) }}</span>
            <span v-if="when" class="when">{{ when }}</span>
          </template>
          <template v-else-if="workspace" #trailing>
            <UserRound v-if="coordinator" :size="12" class="role" data-testid="session-row-coordinator" />
            <span v-if="focus && mr" class="mr" data-testid="session-row-mr">{{ numberLabel(mr) }}</span>
            <span class="workspace-status" :data-tone="workspaceTone" data-testid="session-row-status">
              <span v-if="workspaceLabel" class="workspace-status-label" data-testid="session-row-status-label">{{ workspaceLabel }}</span>
              <StatusDot :status="status" :unseen="unseen" :alive="alive" />
              <span v-if="!workspaceLabel" class="sr-only">{{ statusSummary }}</span>
            </span>
          </template>
          <template v-else #trailing><UserRound v-if="coordinator" :size="12" class="role" data-testid="session-row-coordinator" /><span v-if="mr" class="mr" data-testid="session-row-mr">{{ numberLabel(mr) }}</span><span class="row-meta"><span class="label" data-testid="session-row-label">{{ label }}</span><span v-if="when" class="when">{{ when }}</span></span></template>
        </VRowButton>
        <VIconButton :tabindex="workspace && !cursor ? -1 : undefined" v-if="linked && !phone" class="more conversation vr-reveal" :label="t('workbench.external.open')" data-testid="session-open-conversation" @click="emit('open-conversation')">
          <template #icon><MessageSquare :size="14" /></template>
        </VIconButton>
        <VIconButton :tabindex="workspace && !cursor ? -1 : undefined" class="more vr-reveal" :label="menuLabel" aria-haspopup="menu" data-testid="session-menu" @focus="showStatusOnFocus" @blur="hideStatusOnBlur" @click="showMenu">
          <template #icon><StatusDot v-if="phone" :status="status" :unseen="unseen" :alive="alive" /><Ellipsis v-else :size="14" /></template>
        </VIconButton>
      </div>
      <VButton
        :tabindex="workspace && !cursor ? -1 : undefined"
        v-if="session.suggestion"
        v-tooltip="t('agents.route.suggestTitle', { rule: routeRuleLabel(session.suggestion.rule) })"
        class="suggestion"
        text
        severity="secondary"
        size="small"
        :label="suggestionText"
        :disabled="action.busy.value"
        data-testid="session-route-suggestion"
        @click="applySuggestion"
      />
    </template>
    <PhoneSheet v-if="phone" v-model="actionsOpen" :label="menuLabel" :title="shown ?? session.name" :subtitle="where" close-testid="session-action-close" data-testid="session-action-sheet" @after-hide="onActionSheetHide">
      <div class="action-sheet-groups">
        <div v-for="(group, index) in menuGroups" :key="index" class="action-sheet-group">
          <VRowButton
            v-for="item in group"
            :key="item.key"
            class="action-sheet-item"
            :data-danger="item.danger || undefined"
            :disabled="item.disabled"
            :data-testid="item.testid ?? `session-menu-${item.key}`"
            @click="runSheetAction(item)"
          >
            <template v-if="item.glyph" #leading>
              <component :is="item.glyph" class="action-sheet-icon" :size="18" aria-hidden="true" />
            </template>
            <span class="action-sheet-label">{{ item.label }}</span>
          </VRowButton>
        </div>
      </div>
      <VButton class="action-sheet-cancel" :label="t('common.cancel')" severity="secondary" data-testid="session-action-cancel" @click="actionsOpen = false" />
    </PhoneSheet>
    <VContextMenu v-else ref="menu" :model="menuItems" @keydown.esc="returnMenuFocus">
      <template #item="{ item, props: itemProps }">
        <a v-bind="itemProps.action" :data-testid="item.testid ?? `session-menu-${item.key}`">{{ item.label }}</a>
      </template>
    </VContextMenu>
    <SessionDeleteConfirm v-if="mode === 'confirming-delete'" :name="session.name" :alive="alive !== false" :busy="action.busy.value" @confirm="confirmDelete" @cancel="cancel" />
    <MoveAgentDialog v-if="moving && movableAgent" :agent="movableAgent" @moved="moving = false" @close="moving = false" />
    <VMessage v-if="action.error.value && !(phone && mode === 'renaming')" class="row-error" severity="error" data-testid="session-error">{{ action.error.value }}</VMessage>
  </div>
</template>

<style scoped>
.session-marks {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
}

.session {
  position: relative;
}

.row-line {
  position: relative;
}

.session[data-busy='true'] .row {
  opacity: 0.6;
}

.row[data-current] {
  color: var(--vr-color-text);
}

.row-meta {
  display: grid;
  justify-items: end;
}

.label,
.when,
.mr {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.mr {
  margin-right: var(--vr-space-1);
  font-variant-numeric: tabular-nums;
}

.role {
  flex: none;
  margin-right: var(--vr-space-1);
  color: var(--vr-color-text-subtle);
}

.session:not([data-phone]):is(:hover, :focus-within) .label,
.session:not([data-phone]):is(:hover, :focus-within) .workspace-status {
  visibility: hidden;
}

.workspace-status {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  line-height: 1;
  white-space: nowrap;
}

.workspace-status[data-tone='running'] {
  color: var(--vr-status-running);
}

.workspace-status[data-tone='feedback'] {
  color: var(--vr-status-feedback);
}

.workspace-status[data-tone='unseen'] {
  color: var(--vr-status-unseen);
}

.workspace-status[data-tone='limit'] {
  color: var(--vr-status-limit);
}

.workspace-status[data-tone='crashed'] {
  color: var(--vr-status-crashed);
}

@container workspace-sessions (max-width: 220px) {
  .workspace-status-label {
    display: none;
  }
}

.row[data-unseen='true']:not([data-current]) :deep(.title) {
  font-weight: 600;
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  padding: 0;
  margin: -1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
  border: 0;
}

.row[data-stopped='true']:not([data-current]) .name {
  color: var(--vr-color-text-subtle);
}

.row[data-status='running'] .label {
  color: var(--vr-status-live);
}

.row[data-status='fresh'] .label {
  color: var(--vr-status-fresh);
}

.row[data-status='finished'] .label {
  color: var(--vr-status-finished);
}

.row[data-stopped='true'] .label {
  color: var(--vr-status-stopped);
}

.row[data-status='needs_feedback'] .label {
  color: var(--vr-status-feedback);
}

.row[data-status='terminated'] .label {
  color: var(--vr-status-crashed);
}

.more {
  position: absolute;
  top: 50%;
  right: var(--vr-space-1);
  width: 22px;
  height: 28px;
  transform: translateY(-50%);
}

.more.conversation {
  right: calc(var(--vr-space-1) + 22px);
}

.rename {
  margin-left: var(--vr-space-4);
  width: calc(100% - var(--vr-space-4));
}

.rename-form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.rename-field {
  display: grid;
  gap: var(--vr-space-2);
}

.rename-label {
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-label);
  font-weight: 600;
}

.rename-field input {
  min-inline-size: 0;
  inline-size: 100%;
  min-height: var(--vr-size-control);
  font-size: max(16px, 1rem);
}

.rename-actions {
  display: flex;
  flex: none;
  gap: var(--vr-space-2);
}

.rename-actions > :deep(*) {
  flex: 1 1 0;
  min-inline-size: 0;
}

.suggestion {
  display: flex;
  margin: 0 0 var(--vr-space-1) calc(var(--vr-space-5) + 19px);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-status-limit);
}

.session[data-phone] .row {
  gap: var(--vr-space-2);
  min-height: 44px;
  padding-block: 0;
  padding-inline: var(--vr-space-2) 48px;
}

.session[data-phone] .row:has(.session-location) {
  padding-block: var(--vr-space-1);
}

.session[data-phone] .when {
  flex: none;
  white-space: nowrap;
  font-variant-numeric: tabular-nums;
}

.session[data-phone] .more {
  inset-inline: auto 0;
  inline-size: 44px;
  block-size: 44px;
  min-inline-size: 0;
  opacity: 1;
}

.session[data-phone] .more :deep(.status-icon) { inline-size: 18px; block-size: 18px; }
.session[data-phone] .more:focus-visible { outline: none; }
.session[data-phone] .more:focus-visible :deep(.status-dot) { outline: 2px solid var(--vr-color-focus); outline-offset: 3px; }

.action-sheet-groups {
  display: flex;
  flex: 1 1 auto;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-height: 0;
  overflow-y: auto;
  overscroll-behavior: contain;
}

.action-sheet-group {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding-block: var(--vr-space-1);
}

.action-sheet-item {
  gap: var(--vr-space-3);
  inline-size: 100%;
  min-block-size: var(--vr-size-control);
  padding: var(--vr-space-2) var(--vr-space-3);
  border-radius: var(--vr-radius-lg);
  color: var(--vr-color-text);
  font-weight: 500;
}

.action-sheet-item :deep(.main) {
  white-space: normal;
  overflow-wrap: anywhere;
}

.action-sheet-item:is(:hover, :active, :focus-visible):not(:disabled) {
  background: color-mix(in srgb, var(--vr-color-text) 8%, transparent);
}

.action-sheet-item[data-danger='true'] {
  color: var(--vr-color-danger);
  background: color-mix(in srgb, var(--vr-color-danger) 10%, transparent);
}

.action-sheet-item[data-danger='true']:is(:hover, :active, :focus-visible):not(:disabled) {
  background: color-mix(in srgb, var(--vr-color-danger) 18%, transparent);
}

.action-sheet-icon {
  flex: none;
  color: var(--vr-color-text-muted);
}

.action-sheet-item[data-danger='true'] .action-sheet-icon {
  color: var(--vr-color-danger);
}

.action-sheet-label {
  white-space: normal;
  overflow-wrap: anywhere;
}

.action-sheet-cancel {
  flex: none;
  inline-size: 100%;
  margin-block-start: var(--vr-space-1);
  border-radius: var(--vr-radius-xl);
}

.row-error {
  margin: 0 var(--vr-space-2) var(--vr-space-1) var(--vr-space-5);
}

</style>
