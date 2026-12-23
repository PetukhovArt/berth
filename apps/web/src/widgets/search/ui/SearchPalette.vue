<script setup lang="ts">
import { computed, nextTick, onMounted, shallowRef, useTemplateRef } from 'vue';
import { ArrowRight } from '../../../shared/ui/icons';
import { readContext } from '../../../shared/lib/commands/context';
import { runAction } from '../../../shared/lib/commands/registry';
import { usePickerList } from '../../../shared/lib/usePickerList';
import { listWorktreeMarkdown, type MarkdownEntry } from '../../../shared/lib/markdownFiles';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import PalettePanel from '../../../shared/ui/PalettePanel.vue';
import UiInput from '../../../shared/ui/UiInput.vue';
import { useSessionDock } from '../../../entities/session';
import { openSearch } from '../model/panel';
import type { SearchKind, SearchRow, SearchScope } from '../model/rows';
import { useSearch } from '../model/useSearch';
import SearchEmpty from './SearchEmpty.vue';
import SearchNotes from './SearchNotes.vue';
import SearchResult from './SearchResult.vue';

type PaletteItem = SearchRow | { id: string; kind: 'all' };

const SESSION_LIMIT = 8;
const GROUP_LIMIT = 5;
const ALL: PaletteItem = { id: 'all', kind: 'all' };
const TESTIDS = { sessions: 'quick-switcher-item', mr: 'quick-switcher-item', tasks: 'quick-switcher-item', files: 'quick-switcher-file', actions: 'quick-switcher-action', channels: 'quick-switcher-message', messages: 'quick-switcher-transcript' } as const;

const emit = defineEmits<{ close: [] }>();

const { t, formatNumber } = useI18n();
const { activeWorktree } = useSessionDock();
const input = useTemplateRef<HTMLInputElement>('input');
const list = useTemplateRef<HTMLElement>('list');
const query = shallowRef('');
const scope = shallowRef<SearchScope>('all');
const files = shallowRef<readonly MarkdownEntry[]>([]);
const context = readContext(document.activeElement);

const search = useSearch({ query, scope, files, context, excludeActions: ['agents.quickOpen'], browse: true, limit: (kind: SearchKind) => (kind === 'sessions' ? SESSION_LIMIT : GROUP_LIMIT) });
const { text, groups, rows } = search;

const showAll = computed(() => text.value.length > 0 && search.total.value > 0);
const results = computed<readonly PaletteItem[]>(() => (showAll.value ? [...rows.value, ALL] : rows.value));
const positions = computed(() => new Map(results.value.map((item, at) => [item.id, at])));

function clear() {
  query.value = '';
  input.value?.focus();
}

function openAll() {
  const typed = text.value;
  emit('close');
  openSearch(typed);
}

function choose(item: PaletteItem | undefined, messageKey?: string) {
  if (!item) return;
  if (item.kind === 'all') {
    openAll();
    return;
  }
  if (item.kind === 'actions') {
    emit('close');
    void nextTick(() => runAction(item.action.id, context));
    return;
  }
  if (search.choose(item, messageKey)) emit('close');
}

function onPanelKey(event: KeyboardEvent) {
  if (event.key !== 'Enter' || !(event.ctrlKey || event.metaKey)) return;
  event.preventDefault();
  event.stopPropagation();
  if (text.value) openAll();
}

const { index, onKey } = usePickerList({ results, query, scope, idOf: (item) => item.id, list, choose, close: () => emit('close') });

async function loadFiles() {
  const worktree = activeWorktree.value;
  if (!worktree) return;
  try {
    files.value = await listWorktreeMarkdown(worktree.path);
  } catch {
    files.value = [];
  }
}

onMounted(() => {
  input.value?.focus();
  void loadFiles();
});
</script>

<template>
  <PalettePanel :label="t('search.title')" testid="quick-switcher" back-bar @close="emit('close')" @keydown.capture="onPanelKey">
    <template #search>
      <UiInput
          ref="input"
          v-model="query"
          class="query"
          type="text"
          autocomplete="off"
          :placeholder="t('search.placeholder')"
          :aria-label="t('search.query')"
          data-testid="quick-switcher-input"
          @keydown="onKey"
        />
    </template>
      <SearchNotes
        :too-short="search.tooShort.value"
        :searching="search.searching.value"
        :progress="search.progress.value"
        :error="search.messageError.value"
        compact
        @retry="search.retryMessages"
      />
      <ul ref="list" v-auto-animate class="results vr-sheet-body" role="listbox">
        <template v-for="group in groups" :key="group.kind">
          <li class="group" role="presentation">
            <span>{{ search.groupLabel(group) }}</span>
            <span class="group-count">{{ formatNumber(group.total) }}</span>
          </li>
          <SearchResult
            v-for="row in group.rows"
            :key="row.id"
            :testid="TESTIDS[row.kind]"
            :row="row"
            :query="text"
            :current="positions.get(row.id) === index"
            :blocked="search.blockedReason(row)"
            :heading="row.kind === 'messages' ? search.hitTitle(row.conversation) : ''"
            :folded="search.foldedInto(row)"
            compact
            @hover="index = positions.get(row.id) ?? 0"
            @open="choose(row)"
            @open-conversation="choose(search.foldedInto(row) ?? row, $event)"
          />
        </template>
        <li v-if="search.nothing.value" class="none" role="presentation">
          <p v-if="!text" class="hint" data-testid="quick-switcher-hint-empty">{{ t('search.hint') }}</p>
          <SearchEmpty v-else :query="text" :can-widen="scope !== 'all'" @widen="scope = 'all'" @clear="clear" />
        </li>
        <li v-if="showAll" class="all" role="option" :aria-selected="positions.get(ALL.id) === index" :data-current="positions.get(ALL.id) === index" data-testid="quick-switcher-all" @pointermove="index = positions.get(ALL.id) ?? 0" @click="choose(ALL)">
          <ArrowRight :size="14" class="all-icon" />
          <span>{{ t('search.allResults', { count: formatNumber(search.total.value) }) }}</span>
        </li>
      </ul>
    <template #footer><span data-testid="quick-switcher-hint">{{ t('files.switcher.hint') }}</span></template>
  </PalettePanel>
</template>

<style scoped>
.results {
  container: search-list / inline-size;
  --all-row: calc(var(--vr-size-row) + var(--vr-space-1));
  position: relative;
  padding-bottom: 0;
  scroll-padding-bottom: var(--all-row);
}

.group {
  display: flex;
  align-items: baseline;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2) 10px var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-subtle);
  white-space: nowrap;
}

.group-count {
  font-weight: 400;
  font-variant-numeric: tabular-nums;
}

.all {
  position: sticky;
  bottom: 0;
  z-index: 1;
  background: var(--vr-color-surface-raised);
  box-shadow: 0 -1px 0 var(--vr-color-border);
  display: flex;
  align-items: center;
  gap: var(--vr-space-3);
  min-height: var(--vr-size-row);
  box-sizing: border-box;
  margin-top: var(--vr-space-1);
  padding: var(--vr-space-1) var(--vr-space-3);
  color: var(--vr-color-text);
  cursor: pointer;
  border-radius: var(--vr-radius-md);
}

.all[data-current='true'] {
  background: var(--vr-color-nav-active);
}

.all-icon {
  flex: none;
  color: var(--vr-color-text-subtle);
}

.none {
  display: flex;
}

.hint {
  flex: 1;
  margin: 0;
  padding: var(--vr-space-4) var(--vr-space-3);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  text-align: center;
}

</style>
