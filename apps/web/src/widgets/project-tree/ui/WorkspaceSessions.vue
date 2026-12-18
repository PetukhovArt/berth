<script setup lang="ts">
import { computed, shallowRef, useTemplateRef } from 'vue';
import { useExternalSessions, useSessionDock } from '../../../entities/session';
import { openLeaf, sessionFiltersActive, useWorkTree, workspaceSessionQuery, type WorkNode } from '../../../features/work-tree';
import { t } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';
import ExplorerTree from '../../../shared/ui/explorer-tree/ExplorerTree.vue';
import ArchivedExternalRow from './ArchivedExternalRow.vue';
import ArchivedRow from './ArchivedRow.vue';
import EndedRow from './EndedRow.vue';
import ExternalSessionRow from './ExternalSessionRow.vue';
import SessionRow from './SessionRow.vue';

const list = useTemplateRef<{ focus: () => void; revealCursor: () => Promise<HTMLElement | undefined> }>('list');
const actionRow = shallowRef<string | null>(null);
function trackFocus(event: FocusEvent) {
  actionRow.value = event.target instanceof HTMLElement ? event.target.closest<HTMLElement>('[data-row-id]')?.dataset.rowId ?? null : null;
}
function leaveList(event: FocusEvent) {
  if (event.currentTarget instanceof HTMLElement && !event.currentTarget.contains(event.relatedTarget instanceof Node ? event.relatedTarget : null)) actionRow.value = null;
}
const { workspaceRows } = useWorkTree();
const dock = useDock();
const sessions = useSessionDock();
const external = useExternalSessions();
const selected = computed(() => {
  const key = dock.activeKey.value;
  return key ? external?.terminalOf.value.get(key) ?? key : null;
});

async function rowMenu(event: KeyboardEvent) {
  if (event.key === 'Escape' && event.target instanceof HTMLButtonElement && event.target.closest('.custom')) {
    event.preventDefault();
    list.value?.focus();
    return;
  }
  const context = event.key === 'ContextMenu' || (event.key === 'F10' && event.shiftKey);
  if (!context && event.key !== 'ArrowRight') return;
  if (!(event.currentTarget instanceof HTMLElement) || event.target !== event.currentTarget) return;
  const current = event.currentTarget.querySelector<HTMLElement>('.custom[data-cursor="true"]');
  if (!current) return;
  if (!context && !current.querySelector('button:not(.row-button):not(:disabled)')) return;
  event.preventDefault();
  const node = await list.value?.revealCursor();
  if (!node) return;
  const row = node.querySelector<HTMLElement>('.row-button');
  if (row && context) {
    const { left, bottom } = row.getBoundingClientRect();
    if (!row.dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, cancelable: true, clientX: left, clientY: bottom }))) return;
  }
  const action = node.querySelector<HTMLButtonElement>('button:not(.row-button):not(:disabled)');
  if (action) {
    row?.focus();
    action.focus();
  }
}

async function activate(node: WorkNode, split: boolean) {
  if (node.kind === 'ended-session' || node.kind === 'archived') {
    const row = await list.value?.revealCursor();
    if (row?.dataset.rowId !== node.id) return;
    const target = row.querySelector<HTMLButtonElement>(`[data-testid="${node.kind === 'archived' ? 'archived-restore' : 'ended-open'}"]`);
    if (node.kind === 'ended-session') target?.click();
    else target?.focus();
  } else openLeaf(node, split);
}
</script>

<template>
  <ExplorerTree ref="list" class="workspace-sessions" row-navigation :nodes="workspaceRows" :selected="selected" :label="t('workbench.tabSessions')" :reveal-all="!!workspaceSessionQuery.trim() || sessionFiltersActive" storage-key="berth.workspace.sessions.groups" test-id="workspace-sessions" @open="activate" @keydown="rowMenu" @focusin="trackFocus" @focusout="leaveList">
    <template #row="{ node }">
      <SessionRow v-if="node.kind === 'session' && node.data?.session" workspace :cursor="actionRow === node.id" :session="node.data.session" :linked="node.data.linked" :mark="node.data.providerMark" :work-item="node.data.workItem" :where="node.data.context" :active="node.data.session.key === selected" @return-focus="list?.focus()" @open="split => openLeaf(node, split)" @open-conversation="node.data.linked && sessions.openLinkedConversation(node.data.session, node.data.linked)" />
      <ExternalSessionRow v-else-if="node.kind === 'external' && node.data?.external" workspace :session="node.data.external" :where="node.data.context" :active="node.id.replace(/^recent:/, '') === dock.activeKey.value" @return-focus="list?.focus()" @open="split => openLeaf(node, split)" />
      <EndedRow v-else-if="node.kind === 'ended-session' && node.data?.session" workspace :cursor="actionRow === node.id" :session="node.data.session" :mark="node.data.providerMark" :where="node.data.context" />
      <ArchivedRow v-else-if="node.kind === 'archived' && node.data?.session" workspace :cursor="actionRow === node.id" :session="node.data.session" :mark="node.data.providerMark" :where="node.data.context" />
      <ArchivedExternalRow v-else-if="node.kind === 'archived-external' && node.data?.external" workspace :cursor="actionRow === node.id" :session="node.data.external" :where="node.data.context" @open="split => openLeaf(node, split)" />
    </template>
    <template #empty>
      <p class="empty" role="status" data-testid="workspace-sessions-empty">{{ workspaceSessionQuery.trim() || sessionFiltersActive ? t('workbench.nothingFound') : t('workbench.empty') }}</p>
    </template>
  </ExplorerTree>
</template>

<style scoped>
.workspace-sessions { container: workspace-sessions / inline-size; min-width: 0; }
.workspace-sessions :deep(.row-button) { padding-block: var(--vr-space-2); }
.workspace-sessions:not(:focus-within) :deep(.node[data-cursor='true']:not([data-selected='true'])) { background: transparent; }
.workspace-sessions :deep(.node[data-selected='true']) { box-shadow: inset 2px 0 var(--vr-color-accent); }
.workspace-sessions :deep(.row-button[aria-current='true'] .title) { font-weight: 700; }
.workspace-sessions:focus-visible :deep(.node[data-cursor='true'] .session-location :is(.title, .where)) {
  display: block;
  white-space: normal;
  overflow-wrap: anywhere;
}
.workspace-sessions :deep(.session .more) { pointer-events: none; }
.workspace-sessions :deep(.session:is(:hover, :focus-within) .more) { background: var(--vr-color-surface); pointer-events: auto; }
.empty { padding: var(--vr-space-2); margin: 0; font-size: var(--vr-font-size-label); color: var(--vr-color-text-muted); }
</style>
