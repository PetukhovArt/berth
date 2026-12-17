<script setup lang="ts" generic="T">
import { VMiddleTruncate, vTooltip } from '../kit';
import { computed, nextTick, onMounted, shallowRef, useId, useTemplateRef, watch, type Component } from 'vue';
import { ChevronRight } from '../icons';
import { primaryPressed } from '../../lib/platform';
import type { TreeNode, TreeRow } from './types';

const props = withDefaults(
  defineProps<{
    nodes: TreeNode<T>[];
    storageKey: string;
    label: string;
    selected?: string | null;
    revealAll?: boolean;
    testId?: string;
    rowNavigation?: boolean;
  }>(),
  { selected: null, revealAll: false, testId: 'explorer-tree' },
);

const emit = defineEmits<{ open: [node: TreeNode<T>, split: boolean]; toggle: [id: string, expanded: boolean] }>();

defineSlots<{
  lead?(props: { node: TreeNode<T>; expanded: boolean; icon: Component | undefined }): unknown;
  label?(props: { node: TreeNode<T>; expanded: boolean }): unknown;
  leaf?(props: { node: TreeNode<T>; data: T | undefined; selected: boolean }): unknown;
  rollup?(props: { node: TreeNode<T> }): unknown;
  row?(props: { node: TreeNode<T>; row: TreeRow<T> }): unknown;
  badges?(props: { node: TreeNode<T> }): unknown;
  actions?(props: { node: TreeNode<T>; row: TreeRow<T> }): unknown;
  empty?(): unknown;
}>();

const TYPEAHEAD_MS = 600;

const uid = useId();
const tree = useTemplateRef<HTMLElement>('tree');
const cursor = shallowRef<string | null>(null);
const animate = shallowRef(false);

onMounted(() => void nextTick(() => (animate.value = true)));

function readOverrides(key: string, store: Storage = localStorage): Record<string, boolean> {
  try {
    const raw: unknown = JSON.parse(store.getItem(key) ?? 'null');
    if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {};
    return Object.fromEntries(Object.entries(raw).filter((entry): entry is [string, boolean] => typeof entry[1] === 'boolean'));
  } catch {
    return {};
  }
}

const overrides = shallowRef<Readonly<Record<string, boolean>>>(readOverrides(props.storageKey));
const runOverrides = shallowRef<Readonly<Record<string, boolean>>>(readOverrides(props.storageKey, sessionStorage));
const revealCollapsed = shallowRef<ReadonlySet<string>>(new Set());

watch(
  () => props.storageKey,
  (key) => {
    overrides.value = readOverrides(key);
    runOverrides.value = readOverrides(key, sessionStorage);
  },
);
watch(
  () => props.revealAll,
  () => (revealCollapsed.value = new Set()),
);

function isExpanded(node: TreeNode<T>): boolean {
  if (props.revealAll) return !revealCollapsed.value.has(node.id);
  return (node.forgetExpanded ? runOverrides : overrides).value[node.id] ?? node.defaultExpanded ?? true;
}

function storeExpanded(changes: Record<string, boolean>) {
  const forget = (id: string) => index.value.get(id)?.node.forgetExpanded === true;
  const entries = Object.entries(changes);
  const run = entries.filter(([id]) => forget(id));
  const kept = entries.filter(([id]) => !forget(id));
  if (run.length) {
    runOverrides.value = { ...runOverrides.value, ...Object.fromEntries(run) };
    sessionStorage.setItem(props.storageKey, JSON.stringify(runOverrides.value));
  }
  if (kept.length) {
    overrides.value = { ...overrides.value, ...Object.fromEntries(kept) };
    localStorage.setItem(props.storageKey, JSON.stringify(overrides.value));
  }
}

function setExpanded(id: string, want: boolean) {
  if (props.revealAll) {
    const next = new Set(revealCollapsed.value);
    if (want) next.delete(id);
    else next.add(id);
    revealCollapsed.value = next;
  } else storeExpanded({ [id]: want });
  emit('toggle', id, want);
}

const rows = computed<TreeRow<T>[]>(() => {
  const out: TreeRow<T>[] = [];
  const walk = (nodes: TreeNode<T>[], depth: number, parent: string | null) => {
    for (const node of nodes) {
      const group = node.children !== undefined;
      const expanded = group && isExpanded(node);
      out.push({ id: node.id, depth, parent, node, group, expanded });
      if (expanded && node.children) walk(node.children, depth + 1, node.id);
    }
  };
  walk(props.nodes, 0, null);
  return out;
});

const navigable = computed(() => rows.value.filter((row) => !row.node.inert));

const index = computed(() => {
  const map = new Map<string, { parent: string | null; node: TreeNode<T> }>();
  const walk = (nodes: TreeNode<T>[], parent: string | null) => {
    for (const node of nodes) {
      map.set(node.id, { parent, node });
      if (node.children) walk(node.children, node.id);
    }
  };
  walk(props.nodes, null);
  return map;
});

const domId = (id: string) => `${uid}-${id.replace(/\s+/g, '_')}`;
const activeDescendant = computed(() => (cursor.value && rows.value.some((row) => row.id === cursor.value) ? domId(cursor.value) : undefined));

function setCursor(id: string) {
  cursor.value = id;
  void nextTick(() => {
    const target = Array.from(tree.value?.querySelectorAll<HTMLElement>('[data-row-id]') ?? []).find((element) => element.dataset.rowId === id);
    target?.scrollIntoView({ block: 'nearest' });
  });
}

const revealed = new Set<string>();

watch(
  () => [props.selected, index.value] as const,
  ([id]) => {
    if (!id) revealed.clear();
    if (!id || revealed.has(id) || !index.value.has(id)) return;
    revealed.clear();
    revealed.add(id);
    const shut: string[] = [];
    for (let parent = index.value.get(id)?.parent ?? null; parent; parent = index.value.get(parent)?.parent ?? null) {
      const entry = index.value.get(parent);
      if (entry && !isExpanded(entry.node)) shut.push(parent);
    }
    if (shut.length && !props.revealAll) storeExpanded(Object.fromEntries(shut.map((parent) => [parent, true])));
    setCursor(id);
  },
  { immediate: true },
);

function focusTree() {
  tree.value?.focus({ preventScroll: true });
}

defineExpose({ focus: focusTree });

function onRowClick(row: TreeRow<T>, event: MouseEvent) {
  setCursor(row.id);
  if (row.group) setExpanded(row.id, !row.expanded);
  else emit('open', row.node, primaryPressed(event));
  focusTree();
}

function onFocus() {
  if (cursor.value && navigable.value.some((row) => row.id === cursor.value)) return;
  const first = navigable.value.find((row) => row.id === props.selected) ?? navigable.value[0];
  if (first) cursor.value = first.id;
}

watch(navigable, (list) => {
  if (props.rowNavigation && !list.some((row) => row.id === cursor.value)) cursor.value = list.find((row) => row.id === props.selected)?.id ?? list[0]?.id ?? null;
}, { immediate: true });

let typed = '';
let typedAt = 0;

function typeAhead(char: string, from: number): boolean {
  const now = Date.now();
  typed = now - typedAt > TYPEAHEAD_MS ? char : typed + char;
  typedAt = now;
  const list = navigable.value;
  const needle = typed.toLowerCase();
  const start = typed.length > 1 ? from : from + 1;
  for (let step = 0; step < list.length; step++) {
    const row = list[(Math.max(0, start) + step) % list.length];
    if (row?.node.label.toLowerCase().startsWith(needle)) {
      setCursor(row.id);
      return true;
    }
  }
  return false;
}

function onKey(event: KeyboardEvent) {
  if (event.target !== tree.value) {
    if (!props.rowNavigation || !(event.target instanceof HTMLButtonElement) || !['ArrowUp', 'ArrowDown', 'Home', 'End'].includes(event.key)) return;
    const id = event.target.closest<HTMLElement>('[data-row-id]')?.dataset.rowId;
    if (!id) return;
    cursor.value = id;
    focusTree();
  }
  const list = navigable.value;
  const index = list.findIndex((row) => row.id === cursor.value);
  const current = index >= 0 ? list[index] : undefined;
  const move = (to: number) => {
    const row = list[Math.max(0, Math.min(list.length - 1, to))];
    if (row) setCursor(row.id);
  };
  switch (event.key) {
    case 'ArrowDown':
      move(index + 1);
      break;
    case 'ArrowUp':
      move(index < 0 ? 0 : index - 1);
      break;
    case 'Home':
      move(0);
      break;
    case 'End':
      move(list.length - 1);
      break;
    case 'ArrowRight':
      if (!current?.group) return;
      if (!current.expanded) setExpanded(current.id, true);
      else move(index + 1);
      break;
    case 'ArrowLeft':
      if (!current) return;
      if (current.group && current.expanded) setExpanded(current.id, false);
      else if (current.parent) setCursor(current.parent);
      break;
    case 'Enter':
    case ' ':
      if (!current) return;
      if (current.group) setExpanded(current.id, !current.expanded);
      else emit('open', current.node, primaryPressed(event));
      break;
    default:
      if (event.key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey || !typeAhead(event.key, index)) return;
  }
  event.preventDefault();
}
</script>

<template>
  <div
    ref="tree"
    class="tree"
    :data-animate="animate || undefined"
    role="tree"
    tabindex="0"
    :aria-label="label"
    :aria-activedescendant="activeDescendant"
    :data-testid="testId"
    @keydown="onKey"
    @focus="onFocus"
  >
    <div
      v-for="row in rows"
      :id="domId(row.id)"
      :key="row.id"
      class="node"
      :class="[row.group ? 'group' : 'leaf', { custom: row.node.custom }]"
      :role="row.node.inert ? 'none' : 'treeitem'"
      :aria-level="row.depth + 1"
      :aria-expanded="row.group ? row.expanded : undefined"
      :aria-selected="row.id === selected"
      :data-row-id="row.id"
      :data-kind="row.node.kind"
      :data-cursor="row.id === cursor"
      :data-selected="row.id === selected"
      :style="{ '--depth': row.depth }"
    >
      <i v-for="level in row.depth" :key="level" class="guide" :style="{ '--level': level - 1 }" />
      <slot v-if="row.node.custom" name="row" :node="row.node" :row="row" />
      <button v-else class="toggle" :class="{ 'vr-section-toggle': row.group && row.node.kind === 'session-view' }" tabindex="-1" v-tooltip="row.node.title ?? (row.node.kind === 'session-view' ? undefined : row.node.label)" :data-testid="`tree-${row.node.kind}`" @click="onRowClick(row, $event)">
        <ChevronRight v-if="row.group" :size="14" class="chevron vr-chevron" :data-open="row.expanded" />
        <slot name="lead" :node="row.node" :expanded="row.expanded" :icon="row.expanded && row.node.iconOpen ? row.node.iconOpen : row.node.icon">
          <component :is="row.expanded && row.node.iconOpen ? row.node.iconOpen : row.node.icon" v-if="row.node.icon" :size="14" class="kind-icon" />
        </slot>
        <template v-if="row.group">
          <slot name="label" :node="row.node" :expanded="row.expanded">
            <span class="label" :class="{ 'vr-section-label': row.node.kind === 'session-view' }" :data-kind="row.node.kind">
              <template v-if="row.node.detail">
                <b class="name">{{ row.node.label }}</b>
                <span class="detail">{{ row.node.detail }}</span>
              </template>
              <VMiddleTruncate v-else-if="row.node.kind === 'worktree'" :text="row.node.label" />
              <template v-else>{{ row.node.label }}</template>
            </span>
          </slot>
          <span v-if="row.node.count !== undefined && (!row.expanded || row.node.countAlways)" class="count" v-tooltip="row.node.countTitle" data-testid="tree-count">{{ row.node.count }}</span>
          <slot v-if="!row.expanded" name="rollup" :node="row.node" />
        </template>
        <slot v-else name="leaf" :node="row.node" :data="row.node.data" :selected="row.id === selected">
          <span class="label" :data-kind="row.node.kind">{{ row.node.label }}</span>
        </slot>
      </button>
      <template v-if="!row.node.custom">
        <span v-if="$slots.badges" class="node-badges"><slot name="badges" :node="row.node" /></span>
        <span v-if="$slots.actions" class="node-actions vr-reveal"><slot name="actions" :node="row.node" :row="row" /></span>
      </template>
    </div>
    <slot v-if="!rows.length" name="empty" />
  </div>
</template>

<style scoped>
.tree {
  --indent: 14px;
  outline: none;
}

.node {
  position: relative;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  border-radius: var(--vr-radius-md);
  content-visibility: auto;
  contain-intrinsic-size: auto 28px;
}

.tree[data-animate] .node {
  transition: opacity var(--vr-motion-base) var(--vr-motion-ease-standard);
}

@starting-style {
  .tree[data-animate] .node {
    opacity: 0;
  }
}

:root.vr-reduce-motion .tree .node {
  transition: none;
}

.node.custom {
  display: block;
  padding-left: calc(var(--depth) * var(--indent));
}

.node-badges {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-1);
}

.node[data-cursor='true'] {
  background: var(--vr-color-nav-hover);
}

.node[data-selected='true'] {
  background: var(--vr-color-nav-active);
}

.tree:focus-visible .node[data-cursor='true'] {
  box-shadow: inset 0 0 0 1px var(--vr-color-accent);
}

.guide {
  position: absolute;
  top: 0;
  bottom: 0;
  left: calc(var(--level) * var(--indent) + 13px);
  width: 1px;
  background: var(--vr-color-border);
  pointer-events: none;
}

.toggle {
  display: flex;
  flex: 1;
  align-items: center;
  gap: 7px;
  min-width: 0;
  height: max(28px, var(--vr-row-min));
  min-height: max(28px, var(--vr-row-min));
  padding: 0 4px 0 calc(var(--depth) * var(--indent) + 6px);
  font: inherit;
  font-size: var(--vr-font-size-label);
  text-align: left;
  color: var(--vr-color-text);
  background: none;
  border: 0;
  border-radius: var(--vr-radius-md);
  cursor: pointer;
}

.toggle.vr-section-toggle {
  --vr-section-start: calc(var(--depth) * var(--indent) + var(--vr-space-2));
}

.leaf .toggle {
  padding-left: calc(var(--depth) * var(--indent) + 6px + 14px + 7px);
}

.toggle:hover {
  background: var(--vr-color-nav-hover);
}

.chevron {
  flex: none;
  width: 10px;
  height: 10px;
  color: var(--vr-color-text-subtle);
}

.kind-icon {
  flex: none;
  color: var(--vr-color-text-subtle);
}

.label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.group > .toggle > .label {
  font-weight: 500;
}

.name {
  font-weight: 600;
}

.detail {
  display: none;
}

.group[aria-level='1'] > .toggle > .label:not(.vr-section-label) {
  font-weight: 600;
}

.count {
  flex: none;
  padding: 0 0 0 var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  font-variant-numeric: tabular-nums;
  color: var(--vr-color-text-muted);
}

.node-actions {
  display: inline-flex;
  flex: none;
  align-items: center;
  opacity: 0;
}

.node:hover .node-actions,
.node[data-cursor='true'] .node-actions,
.node-actions:focus-within {
  opacity: 1;
}
</style>
