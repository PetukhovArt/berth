<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, shallowRef, useTemplateRef } from 'vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import PalettePanel from '../../../shared/ui/PalettePanel.vue';
import { paletteOpen, palettePreviousFocus, readContext, resolvePaletteOpener } from '../../../shared/lib/commands/context';
import { fuzzyScore } from '../../../shared/lib/fuzzy';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { usePickerList } from '../../../shared/lib/usePickerList';
import { isAvailable, listActions, recentActionIds, runAction, type Action } from '../../../shared/lib/commands/registry';

import UiInput from '../../../shared/ui/UiInput.vue';
const { t } = useI18n();
const input = useTemplateRef<HTMLInputElement>('input');
const list = useTemplateRef<HTMLElement>('list');
const query = shallowRef('');
const previousFocus = resolvePaletteOpener(document.activeElement);
const context = readContext(previousFocus);
let handingOff = false;
if (previousFocus) palettePreviousFocus.value = previousFocus;

const available = computed(() => listActions().filter((action) => isAvailable(action, context)));

const results = computed<readonly Action[]>(() => {
  const recent = recentActionIds.value;
  const rank = (action: Action) => {
    const position = recent.indexOf(action.id);
    return position === -1 ? Number.MAX_SAFE_INTEGER : position;
  };
  const text = query.value.trim();
  if (!text) return [...available.value].sort((a, b) => rank(a) - rank(b));
  return available.value
    .map((action, order) => ({ action, order, score: fuzzyScore(text, `${t(action.category)} ${t(action.title)} ${action.id}`) }))
    .filter((item): item is { action: Action; order: number; score: number } => item.score !== null)
    .sort((a, b) => b.score - a.score || rank(a.action) - rank(b.action) || a.order - b.order)
    .map((item) => item.action);
});

function close(restoreFocus: boolean) {
  paletteOpen.value = false;
  if (restoreFocus && previousFocus?.isConnected) void nextTick(() => previousFocus.focus({ preventScroll: true }));
}

function choose(action: Action | undefined) {
  if (!action) return;
  handingOff = true;
  palettePreviousFocus.value = previousFocus;
  close(false);
  void nextTick(() => {
    try {
      runAction(action.id);
    } finally {
      if (palettePreviousFocus.value === previousFocus) palettePreviousFocus.value = null;
    }
  });
}

const { index, onKey } = usePickerList({ results, query, list, choose, close: () => close(true) });

onMounted(() => input.value?.focus());
onBeforeUnmount(() => {
  if (!handingOff && palettePreviousFocus.value === previousFocus) palettePreviousFocus.value = null;
});
</script>

<template>
  <PalettePanel :label="t('commands.palette.label')" testid="command-palette" back-bar @close="close(true)">
    <template #search>
      <UiInput
          ref="input"
          v-model="query"
          class="query"
          type="text"
          :placeholder="t('commands.palette.placeholder')"
          :aria-label="t('commands.palette.search')"
          data-testid="command-palette-input"
          @keydown="onKey"
        />
    </template>
      <ul ref="list" v-auto-animate class="results vr-sheet-body" role="listbox">
        <li
          v-for="(action, position) in results"
          :key="action.id"
          class="item"
          role="option"
          :aria-selected="position === index"
          :data-current="position === index"
          :data-action-id="action.id"
          data-testid="command-palette-item"
          @pointermove="index = position"
          @click="choose(action)"
        >
          <span class="title">{{ t(action.title) }}</span>
          <span class="category">{{ t(action.category) }}</span>
          <kbd v-if="shortcutLabel(action.id)" class="shortcut vr-key-hint">{{ shortcutLabel(action.id) }}</kbd>
        </li>
        <li v-if="!results.length" class="none">{{ t('commands.palette.empty') }}</li>
      </ul>
    <template #footer><span data-testid="command-palette-hint">{{ t('commands.palette.footer') }}</span></template>
  </PalettePanel>
</template>

<style scoped>
.item {
  display: flex;
  align-items: center;
  gap: 10px;
  min-height: max(36px, var(--vr-row-min));
  box-sizing: border-box;
  padding: var(--vr-space-1) 10px;
  white-space: nowrap;
  cursor: default;
  border-radius: var(--vr-radius-md);
}

.item[data-current='true'] {
  background: var(--vr-color-nav-active);
}

.title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  color: var(--vr-color-text);
  text-overflow: ellipsis;
}

.category {
  flex: none;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.shortcut {
  flex: none;
  padding: 0 5px;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  border: 1px solid var(--vr-color-border-strong);
  border-radius: 4px;
}

.none {
  padding: var(--vr-space-6);
  color: var(--vr-color-text-muted);
  text-align: center;
}

</style>
