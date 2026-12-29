<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch, type ShallowRef } from 'vue';
import { Check, ChevronDown, ChevronRight, ChevronUp, Columns2, Folder, FolderOpen, ListTree, Rows2, Search, WrapText, X } from '../../../shared/ui/icons';
import { useIsPhone, VButton, VInputText, VMiddleTruncate, VRowButton, VRowList, VSelectButton, VTag, VToggleButton, vTooltip, VIconButton } from '../../../shared/ui/kit';
import type { DiffFile, Discussion } from '../../../shared/api/connectors/api';
import type { PromptQuote } from '../../../entities/session';
import { t, compareText } from '../../../shared/lib/i18n/i18n';
import SidePane from '../../../shared/ui/SidePane.vue';
import DiffFileBody from './DiffFileBody.vue';
import { isMarkdownPath, type PreviewSource } from '../lib/fileBase';
import MarkdownPreview from './MarkdownPreview.vue';
import { fingerprint, loadMarks, saveMarks, type Marks } from '../lib/reviewed';
import { parsePatch } from '../lib/patch';
import { MIN_SPLIT_WIDTH } from '../lib/splitWidth';
import { flatName, treePlace } from '../lib/treePlace';
const props = defineProps<{ files: DiffFile[]; discussions: Discussion[]; connector?: string; project?: string; headSha?: string; requestUrl?: string; root?: string; quotable?: boolean; state?: { text: string; testid: string; alert?: boolean } | null }>();
const emit = defineEmits<{ quote: [quote: PromptQuote] }>();

type Mode = 'unified' | 'split';
type IndexSet = ShallowRef<ReadonlySet<number>>;
type TreeRow = { key: string; kind: 'dir' | 'file'; depth: number; name: string; path: string; index: number; additions: number; deletions: number; open: boolean };
type TreeNode = { name: string; path: string; dirs: Map<string, TreeNode>; files: number[] };
type Located = { discussion: Discussion; file: number; line: number };

const MODE_KEY = 'berth.diff.mode';
const WRAP_KEY = 'berth.diff.wrap';
const LINE_HEIGHT = 20;
const SETTLE_FRAMES = 8;
const SETTLE_LIMIT = 90;
const EMPTY: Discussion[] = [];
const SCROLL_KEYS: ReadonlySet<string> = new Set(['ArrowUp', 'ArrowDown', 'PageUp', 'PageDown', 'Home', 'End', ' ']);

function storedMode(): Mode {
  try {
    return localStorage.getItem(MODE_KEY) === 'split' ? 'split' : 'unified';
  } catch {
    return 'unified';
  }
}

function storedWrap(): boolean {
  try {
    return localStorage.getItem(WRAP_KEY) === '1';
  } catch {
    return false;
  }
}

const mode = shallowRef<Mode>(storedMode());
const phone = useIsPhone();
const paneWidth = shallowRef(0);
const splitFits = computed(() => paneWidth.value === 0 || paneWidth.value >= MIN_SPLIT_WIDTH);
const shownMode = computed<Mode>(() => (phone.value || !splitFits.value ? 'unified' : mode.value));
const wrap = shallowRef(storedWrap());
const filter = shallowRef('');
const filesOpen = shallowRef(false);
const pinned = shallowRef(-1);
const collapsed: IndexSet = shallowRef(new Set<number>());
const shown: IndexSet = shallowRef(new Set<number>());
const expanded: IndexSet = shallowRef(new Set<number>());
const previewing: IndexSet = shallowRef(new Set<number>());
const closedDirs = shallowRef<ReadonlySet<string>>(new Set());
const activeIndex = shallowRef(0);
const threadCursor = shallowRef(-1);
const flashId = shallowRef<string | null>(null);
const picked = shallowRef<{ file: number; anchor: number; from: number; to: number } | null>(null);

const root = useTemplateRef<HTMLElement>('root');
const scroller = useTemplateRef<HTMLElement>('scroller');
const fileEls: (HTMLElement | null)[] = [];
let observer: IntersectionObserver | undefined;
let flashTimer: ReturnType<typeof setTimeout> | undefined;
let frame = 0;
let settleFrame = 0;
let settling = false;

function setMode(next: Mode) {
  mode.value = next;
  try {
    localStorage.setItem(MODE_KEY, next);
  } catch {
    return;
  }
}

function toggleWrap() {
  wrap.value = !wrap.value;
  try {
    localStorage.setItem(WRAP_KEY, wrap.value ? '1' : '0');
  } catch {
    return;
  }
}

function toggle(set: IndexSet, index: number) {
  const next = new Set(set.value);
  if (!next.delete(index)) next.add(index);
  set.value = next;
}

function include(set: IndexSet, index: number) {
  if (!set.value.has(index)) set.value = new Set(set.value).add(index);
}

function exclude(set: IndexSet, index: number) {
  if (!set.value.has(index)) return;
  const next = new Set(set.value);
  next.delete(index);
  set.value = next;
}

function pickLine(file: number, line: number, extend: boolean) {
  const current = picked.value;
  if (extend && current?.file === file) picked.value = { file, anchor: current.anchor, from: Math.min(current.anchor, line), to: Math.max(current.anchor, line) };
  else if (current?.file === file && current.from === line && current.to === line) picked.value = null;
  else picked.value = { file, anchor: line, from: line, to: line };
}

const toggleCollapsed = (index: number) => toggle(collapsed, index);
const expandFile = (index: number) => include(expanded, index);

const previewSource = computed((): PreviewSource | null => {
  if (props.root) return { kind: 'local', root: props.root };
  const { connector, project, headSha, requestUrl } = props;
  return connector && project && headSha && requestUrl ? { kind: 'forge', connector, project, sha: headSha, requestUrl } : null;
});

function canPreview(file: DiffFile): boolean {
  return previewSource.value !== null && file.status !== 'deleted' && isMarkdownPath(file.new_path);
}

function setPreview(index: number, on: boolean) {
  if (on) include(previewing, index);
  else exclude(previewing, index);
}

const scope = computed(() => props.requestUrl ?? props.root ?? '');
const marks = shallowRef<Marks>(loadMarks(scope.value));
const fingerprints = computed(() => props.files.map((file) => fingerprint(`${file.old_path}\n${file.status}\n${file.patch}`)));
const reviewedFlags = computed(() => props.files.map((file, i) => marks.value[file.new_path] === fingerprints.value[i]));
const reviewedCount = computed(() => reviewedFlags.value.filter(Boolean).length);

watch(scope, (next) => (marks.value = loadMarks(next)));

function toggleReviewed(index: number) {
  if (!scope.value) return;
  const file = props.files[index];
  if (!file) return;
  const next = { ...marks.value };
  if (reviewedFlags.value[index]) delete next[file.new_path];
  else next[file.new_path] = fingerprints.value[index]!;
  marks.value = next;
  saveMarks(scope.value, next);
}

const totals = computed(() => props.files.reduce((acc, f) => ({ additions: acc.additions + f.additions, deletions: acc.deletions + f.deletions }), { additions: 0, deletions: 0 }));

const query = computed(() => filter.value.trim().toLowerCase());

const visible = computed<number[]>(() => {
  const needle = query.value;
  const indexes: number[] = [];
  props.files.forEach((file, index) => {
    if (!needle || file.new_path.toLowerCase().includes(needle) || file.old_path.toLowerCase().includes(needle)) indexes.push(index);
  });
  return indexes;
});

const visibleSet = computed(() => new Set(visible.value));
const entries = computed(() => visible.value.map((i) => ({ file: props.files[i]!, i })));

const estimates = computed(() =>
  props.files.map((file) => {
    let count = 1;
    for (let at = file.patch.indexOf('\n'); at !== -1; at = file.patch.indexOf('\n', at + 1)) count++;
    return count * LINE_HEIGHT + 24;
  }),
);

const fileDiscussions = computed<Discussion[][]>(() => {
  const byPath = new Map<string, Discussion[]>();
  for (const d of props.discussions) {
    const path = d.position?.path;
    if (!path) continue;
    const list = byPath.get(path);
    if (list) list.push(d);
    else byPath.set(path, [d]);
  }
  return props.files.map((file) => {
    const current = byPath.get(file.new_path) ?? EMPTY;
    if (file.old_path === file.new_path) return current;
    const merged = [...current, ...(byPath.get(file.old_path) ?? EMPTY)];
    return merged.length ? merged : EMPTY;
  });
});

function filePath(file: DiffFile): string {
  return file.status === 'renamed' && file.old_path !== file.new_path ? `${file.old_path} → ${file.new_path}` : file.new_path;
}

function note(file: DiffFile): string | null {
  if (file.binary) return t('forge.diff.note.binary');
  if (file.too_large) return t('forge.diff.note.tooLarge');
  if (!file.patch) return file.status === 'renamed' ? t('forge.diff.note.renamed') : t('forge.diff.note.unchanged');
  return null;
}

const STATUS_SEVERITY = { added: 'success', deleted: 'danger', modified: 'secondary', renamed: 'info' } as const;
const STATUS_MARK: Record<DiffFile['status'], string> = { added: 'A', deleted: 'D', modified: 'M', renamed: 'R' };
const modeOptions = computed(() => [
  { value: 'unified', label: t('forge.diff.unified'), title: t('forge.diff.unified'), testId: 'diff-mode-unified' },
  { value: 'split', label: t('forge.diff.split'), title: splitFits.value ? t('forge.diff.split') : t('forge.diff.splitNeedsWidth'), testId: 'diff-mode-split', disabled: !splitFits.value },
]);
const fileViewOptions = computed(() => [
  { value: 'code', label: t('forge.diff.code'), testId: 'diff-file-code' },
  { value: 'preview', label: t('forge.diff.preview'), testId: 'diff-file-preview' },
]);
const STATUS_TITLE_KEY = { added: 'forge.diff.status.added', deleted: 'forge.diff.status.deleted', modified: 'forge.diff.status.modified', renamed: 'forge.diff.status.renamed' } as const;

function buildTree(): TreeNode {
  const top: TreeNode = { name: '', path: '', dirs: new Map(), files: [] };
  props.files.forEach((file, index) => {
    let node = top;
    for (const part of treePlace(file).dirs) {
      let child = node.dirs.get(part);
      if (!child) {
        child = { name: part, path: node.path ? `${node.path}/${part}` : part, dirs: new Map(), files: [] };
        node.dirs.set(part, child);
      }
      node = child;
    }
    node.files.push(index);
  });
  return top;
}

function sumOf(node: TreeNode): { additions: number; deletions: number } {
  let additions = 0;
  let deletions = 0;
  for (const index of node.files) {
    additions += props.files[index]!.additions;
    deletions += props.files[index]!.deletions;
  }
  for (const child of node.dirs.values()) {
    const sum = sumOf(child);
    additions += sum.additions;
    deletions += sum.deletions;
  }
  return { additions, deletions };
}

const treeRows = computed<TreeRow[]>(() => {
  if (query.value) {
    return visible.value.map((index) => {
      const file = props.files[index]!;
      return { key: `f${index}`, kind: 'file' as const, depth: 0, name: flatName(file), path: file.new_path, index, additions: file.additions, deletions: file.deletions, open: false };
    });
  }
  const rows: TreeRow[] = [];
  const walk = (node: TreeNode, depth: number) => {
    for (const dir of [...node.dirs.values()].sort((a, b) => compareText(a.name, b.name))) {
      let tail = dir;
      let name = dir.name;
      while (tail.files.length === 0 && tail.dirs.size === 1) {
        tail = [...tail.dirs.values()][0]!;
        name = `${name}/${tail.name}`;
      }
      const open = !closedDirs.value.has(tail.path);
      const sum = sumOf(tail);
      rows.push({ key: `d${tail.path}`, kind: 'dir', depth, name, path: tail.path, index: -1, additions: sum.additions, deletions: sum.deletions, open });
      if (open) walk(tail, depth + 1);
    }
    const ordered = [...node.files].sort((a, b) => compareText(props.files[a]!.new_path, props.files[b]!.new_path));
    for (const index of ordered) {
      const file = props.files[index]!;
      rows.push({ key: `f${index}`, kind: 'file', depth, name: treePlace(file).name, path: file.new_path, index, additions: file.additions, deletions: file.deletions, open: false });
    }
  };
  walk(buildTree(), 0);
  return rows;
});

function toggleDir(row: TreeRow) {
  const next = new Set(closedDirs.value);
  if (!next.delete(row.path)) next.add(row.path);
  closedDirs.value = next;
}

function alignTo(index: number) {
  const el = fileEls[index];
  const host = scroller.value;
  if (el && host) host.scrollTo({ top: el.offsetTop });
}

function release() {
  pinned.value = -1;
  settling = false;
  cancelAnimationFrame(settleFrame);
}

function settle(index: number) {
  cancelAnimationFrame(settleFrame);
  settling = true;
  let stable = 0;
  let frames = 0;
  let last = Number.NaN;
  const step = () => {
    if (pinned.value !== index) return;
    alignTo(index);
    const top = fileEls[index]?.offsetTop ?? Number.NaN;
    stable = top === last ? stable + 1 : 0;
    last = top;
    if (stable >= SETTLE_FRAMES || ++frames >= SETTLE_LIMIT) {
      settling = false;
      return;
    }
    settleFrame = requestAnimationFrame(step);
  };
  step();
}

function pickFile(index: number) {
  filesOpen.value = false;
  void scrollToFile(index);
}

async function scrollToFile(index: number) {
  if (index < 0 || index >= props.files.length) return;
  if (!visibleSet.value.has(index)) {
    filter.value = '';
    await nextTick();
  }
  activeIndex.value = index;
  pinned.value = index;
  exclude(collapsed, index);
  include(shown, index);
  alignTo(index);
  await nextTick();
  settle(index);
}

function trackActive() {
  frame = 0;
  const host = scroller.value;
  if (!host) return;
  if (pinned.value >= 0) {
    const el = fileEls[pinned.value];
    const atEnd = host.scrollTop + host.clientHeight >= host.scrollHeight - 2;
    if (settling || (el && (Math.abs(el.offsetTop - host.scrollTop) <= 2 || atEnd))) {
      activeIndex.value = pinned.value;
      return;
    }
    pinned.value = -1;
  }
  const edge = host.scrollTop + 8;
  let current = visible.value[0] ?? 0;
  for (const i of visible.value) {
    const el = fileEls[i];
    if (!el) continue;
    if (el.offsetTop > edge) break;
    current = i;
  }
  activeIndex.value = current;
}

function stepFile(delta: 1 | -1) {
  const list = visible.value;
  if (!list.length) return;
  const at = list.indexOf(activeIndex.value);
  let next: number;
  if (at >= 0) next = list[Math.min(Math.max(at + delta, 0), list.length - 1)]!;
  else next = delta > 0 ? (list.find((i) => i > activeIndex.value) ?? list.at(-1)!) : ([...list].reverse().find((i) => i < activeIndex.value) ?? list[0]!);
  void scrollToFile(next);
}

function onScroll() {
  if (!frame) frame = requestAnimationFrame(trackActive);
}

const unresolved = computed<Located[]>(() => {
  const located: Located[] = [];
  fileDiscussions.value.forEach((list, file) => {
    if (!visibleSet.value.has(file)) return;
    for (const d of list) {
      if (d.resolvable && !d.resolved) located.push({ discussion: d, file, line: d.position?.new_line ?? d.position?.old_line ?? 0 });
    }
  });
  return located.sort((a, b) => a.file - b.file || a.line - b.line);
});

function findThread(id: string): HTMLElement | null {
  return scroller.value?.querySelector<HTMLElement>(`[data-thread-id="${CSS.escape(id)}"]`) ?? null;
}

async function revealThread(id: string, fileIndex: number) {
  release();
  if (!visibleSet.value.has(fileIndex)) {
    filter.value = '';
    await nextTick();
  }
  include(shown, fileIndex);
  exclude(collapsed, fileIndex);
  await nextTick();
  let el = findThread(id);
  if (!el) {
    include(expanded, fileIndex);
    await nextTick();
    el = findThread(id);
  }
  if (!el) {
    await scrollToFile(fileIndex);
    return;
  }
  activeIndex.value = fileIndex;
  el.scrollIntoView({ block: 'center' });
  flashId.value = id;
  clearTimeout(flashTimer);
  flashTimer = setTimeout(() => (flashId.value = null), 1500);
}

function stepThread(delta: 1 | -1) {
  const list = unresolved.value;
  if (!list.length) return;
  threadCursor.value = (threadCursor.value + delta + list.length) % list.length;
  const target = list[threadCursor.value]!;
  void revealThread(target.discussion.id, target.file);
}

function focusThread(id: string) {
  const index = fileDiscussions.value.findIndex((list) => list.some((d) => d.id === id));
  if (index >= 0) void revealThread(id, index);
}

function onKey(event: KeyboardEvent) {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  const target = event.target as HTMLElement | null;
  if (target?.closest('input, textarea, select, [contenteditable="true"]')) return;
  if (event.key === 'j') stepFile(1);
  else if (event.key === 'k') stepFile(-1);
  else if (event.key === 'n') stepThread(1);
  else if (event.key === 'p') stepThread(-1);
  else {
    if (SCROLL_KEYS.has(event.key)) release();
    return;
  }
  event.preventDefault();
}

function observeAll() {
  observer?.disconnect();
  const host = scroller.value;
  if (!host) return;
  observer = new IntersectionObserver(
    (entries) => {
      const fresh: number[] = [];
      for (const entry of entries) {
        if (!entry.isIntersecting) continue;
        fresh.push(Number((entry.target as HTMLElement).dataset.index));
        observer?.unobserve(entry.target);
      }
      if (fresh.length) shown.value = new Set([...shown.value, ...fresh]);
    },
    { root: host, rootMargin: '800px 0px' },
  );
  for (let i = 0; i < props.files.length; i++) {
    const el = fileEls[i];
    if (el && !shown.value.has(i)) observer.observe(el);
  }
}

watch(visible, async (list) => {
  release();
  threadCursor.value = -1;
  if (!list.includes(activeIndex.value)) activeIndex.value = list[0] ?? 0;
  scroller.value?.scrollTo({ top: 0 });
  await nextTick();
  observeAll();
});

watch(
  () => props.files,
  async () => {
    release();
    shown.value = new Set();
    collapsed.value = new Set();
    expanded.value = new Set();
    previewing.value = new Set();
    picked.value = null;
    activeIndex.value = 0;
    threadCursor.value = -1;
    fileEls.length = props.files.length;
    await nextTick();
    observeAll();
  },
);

let paneObserver: ResizeObserver | undefined;

onMounted(() => {
  fileEls.length = props.files.length;
  observeAll();
  const el = scroller.value;
  if (!el) return;
  paneWidth.value = el.clientWidth;
  paneObserver = new ResizeObserver(() => {
    paneWidth.value = el.clientWidth;
  });
  paneObserver.observe(el);
});

onBeforeUnmount(() => {
  observer?.disconnect();
  paneObserver?.disconnect();
  cancelAnimationFrame(settleFrame);
  clearTimeout(flashTimer);
  if (frame) cancelAnimationFrame(frame);
});

function focusFile(path: string): boolean {
  const index = props.files.findIndex((file) => file.new_path === path || file.old_path === path);
  if (index < 0) return false;
  pickFile(index);
  return true;
}

defineExpose({ focusThread, focusFile, root });
</script>

<template>
  <div ref="root" class="diff vr-master-detail" :data-detail="!filesOpen" tabindex="0" data-testid="diff-view" @keydown="onKey">
    <SidePane class="tree vr-master" storage-key="berth.diff.treeWidth" :default-width="260" :label="t('forge.diff.treeWidth')" handle-testid="diff-tree-resize-handle" data-testid="diff-tree">
      <div v-if="!phone" class="tree-head" data-testid="diff-tree-head">
        <span class="summary"><span class="count">{{ t('forge.diff.fileCount', { count: files.length }) }}</span> <span class="add">+{{ totals.additions }}</span> <span class="del">−{{ totals.deletions }}</span></span>
        <slot name="scope" />
      </div>
      <div class="tree-filter">
        <Search :size="14" />
        <VInputText v-model="filter" class="tree-input" :placeholder="t('forge.diff.filter')" autocomplete="off" data-testid="diff-filter" />
        <VIconButton class="vr-phone-only" :label="t('mobile.back')" data-testid="diff-files-close" @click="filesOpen = false">
          <template #icon><X :size="16" /></template>
        </VIconButton>
      </div>
      <VRowList v-auto-animate class="tree-list">
        <template v-for="row in treeRows" :key="row.key">
          <VRowButton v-if="row.kind === 'dir'" density="compact" :depth="row.depth" class="dir" @click="toggleDir(row)">
            <template #leading><component :is="row.open ? FolderOpen : Folder" :size="14" /></template>
            {{ row.name }}
            <template #trailing><span class="counts"><span class="add">+{{ row.additions }}</span> <span class="del">−{{ row.deletions }}</span></span></template>
          </VRowButton>
          <VRowButton v-else v-tooltip="row.path" density="compact" :depth="row.depth" :active="activeIndex === row.index" data-testid="diff-tree-file" @click="pickFile(row.index)">
            <template #leading>
              <span v-tooltip="t(STATUS_TITLE_KEY[files[row.index]!.status])" class="mark" :data-status="files[row.index]!.status">{{ STATUS_MARK[files[row.index]!.status] }}</span>
            </template>
            {{ row.name }}
            <template #trailing>
              <span class="tree-meta">
                <Check v-if="reviewedFlags[row.index]" :size="12" class="tree-reviewed" data-testid="diff-tree-reviewed" />
                <span class="counts"><span class="add">+{{ row.additions }}</span> <span class="del">−{{ row.deletions }}</span></span>
              </span>
            </template>
          </VRowButton>
        </template>
        <p v-if="!treeRows.length && files.length" class="tree-empty vr-phone-only">{{ t('common.noResults') }}</p>
      </VRowList>
    </SidePane>

    <div class="main vr-detail">
      <header class="toolbar">
        <VButton class="vr-phone-only" size="small" severity="secondary" text :label="t('forge.diff.files')" data-testid="diff-files-open" @click="filesOpen = true">
          <template #icon><ListTree :size="14" /></template>
        </VButton>
        <template v-if="phone">
          <span class="summary"><span class="count">{{ t('forge.diff.fileCount', { count: files.length }) }}</span> <span class="add">+{{ totals.additions }}</span> <span class="del">−{{ totals.deletions }}</span></span>
          <slot name="scope" />
        </template>
        <span v-if="scope && files.length" class="summary reviewed-count" data-testid="diff-reviewed-count">{{ t('forge.diff.reviewedCount', { done: reviewedCount, total: files.length }) }}</span>
        <span class="spacer" />
        <span v-if="unresolved.length" class="group">
          <VIconButton :tip="t('forge.diff.prevThreadTitle')" :label="t('forge.diff.prevThread')" data-testid="diff-prev-thread" @click="stepThread(-1)">
            <template #icon><ChevronUp :size="14" /></template>
          </VIconButton>
          <span class="nowrap">{{ t('forge.diff.unresolvedCount', { count: unresolved.length }) }}</span>
          <VIconButton :tip="t('forge.diff.nextThreadTitle')" :label="t('forge.diff.nextThread')" data-testid="diff-next-thread" @click="stepThread(1)">
            <template #icon><ChevronDown :size="14" /></template>
          </VIconButton>
        </span>
        <VToggleButton v-tooltip="t('forge.diff.wrap')" :model-value="wrap" size="small" :aria-label="t('forge.diff.wrap')" data-testid="diff-wrap" @update:model-value="toggleWrap">
          <WrapText :size="14" /><span class="tool-label vr-wide-only">{{ t('forge.diff.wrap') }}</span>
        </VToggleButton>
        <VSelectButton class="vr-wide-only" :model-value="shownMode" :options="modeOptions" :label="t('forge.diff.modeLabel')" @update:model-value="setMode($event as Mode)">
          <template #option="{ option }"><component :is="option.value === 'split' ? Columns2 : Rows2" :size="14" /><span class="tool-label vr-wide-only">{{ option.label }}</span></template>
        </VSelectButton>
        <slot name="actions" />
      </header>

      <div ref="scroller" v-auto-animate class="files" data-testid="diff-files" @scroll.passive="onScroll" @wheel.passive="release" @pointerdown="release" @touchstart.passive="release">
        <div v-if="state" class="state" :role="state.alert ? 'alert' : undefined" :data-testid="state.testid">
          <p class="state-text">{{ state.text }}</p>
          <div class="state-actions"><slot name="state-actions" /></div>
        </div>
        <div v-else-if="!files.length" class="state" data-testid="diff-empty">
          <p class="state-text">{{ t('forge.diff.noFiles') }}</p>
        </div>
        <div v-else-if="!visible.length" class="state" data-testid="diff-no-match">
          <p class="state-text">{{ t('common.noResults') }}</p>
          <div class="state-actions"><VButton size="small" severity="secondary" :label="t('forge.diff.clearFilter')" @click="filter = ''" /></div>
        </div>
        <section v-for="{ file, i } in entries" :key="`${file.old_path}>${file.new_path}`" :ref="(el) => (fileEls[i] = el as HTMLElement | null)" class="file" :data-index="i" data-testid="diff-file">
          <header class="file-head" role="button" tabindex="0" :aria-expanded="!collapsed.has(i)" @click="toggleCollapsed(i)" @keydown.enter.self.prevent="toggleCollapsed(i)" @keydown.space.self.prevent="toggleCollapsed(i)">
            <ChevronRight :size="14" class="chev vr-chevron" :data-open="!collapsed.has(i)" />
            <VMiddleTruncate v-tooltip="filePath(file)" class="path" :text="filePath(file)" />
            <VTag class="pill" :severity="STATUS_SEVERITY[file.status]" rounded :value="t(STATUS_TITLE_KEY[file.status])" data-testid="diff-file-status" />
            <span class="counts"><span class="add">+{{ file.additions }}</span> <span class="del">−{{ file.deletions }}</span></span>
            <span class="spacer" />
            <span v-if="canPreview(file)" class="head-control" @click.stop>
              <VSelectButton :model-value="previewing.has(i) ? 'preview' : 'code'" :options="fileViewOptions" :label="t('forge.diff.fileView')" @update:model-value="setPreview(i, $event === 'preview')" />
            </span>
            <span v-if="scope" class="head-control" @click.stop>
              <VToggleButton :model-value="reviewedFlags[i]" size="small" data-testid="diff-file-reviewed" @update:model-value="toggleReviewed(i)">
                <Check :size="14" />{{ t('forge.diff.reviewed') }}
              </VToggleButton>
            </span>
          </header>

          <template v-if="!collapsed.has(i)">
            <MarkdownPreview v-if="previewing.has(i) && previewSource && canPreview(file)" :source="previewSource" :path="file.new_path" />
            <p v-else-if="note(file)" class="file-note" data-testid="diff-note">{{ note(file) }}</p>
            <DiffFileBody
              v-else-if="shown.has(i)"
              :file="file"
              :discussions="fileDiscussions[i] ?? []"
              :mode="shownMode"
              :expanded="expanded.has(i)"
              :wrap="wrap"
              :flash-id="flashId"
              :connector="connector"
              :pickable="quotable"
              :picked="picked?.file === i ? picked : null"
              @pick="(index, extend) => pickLine(i, index, extend)"
              @expand="expandFile(i)"
              @quote="emit('quote', $event)"
              @clear="picked = null"
            />
            <div v-else class="placeholder" :style="{ height: `${estimates[i]}px` }" />
          </template>
        </section>
      </div>
    </div>
  </div>
</template>

<style scoped>
.diff {
  display: flex;
  width: 100%;
  height: 100%;
  min-height: 0;
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-sm);
  outline: none;
}

.tree-filter {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2);
  color: var(--vr-color-text-muted);
  border-bottom: 1px solid var(--vr-color-border);
}

.tree-input {
  flex: 1;
  min-width: 0;
}

.tree-list {
  flex: 1;
  min-height: 0;
  padding: var(--vr-space-1) 6px;
  overflow: auto;
}

.tree-empty {
  margin: var(--vr-space-3) calc(var(--vr-space-3) - 6px);
  color: var(--vr-color-text-muted);
}

.tree-meta {
  display: inline-flex;
  align-items: center;
  gap: 7px;
}

.tree-reviewed {
  flex: none;
  color: var(--vr-color-success);
}

.head-control {
  display: inline-flex;
  flex: none;
}

.tree-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-2);
  min-height: 40px;
  box-sizing: border-box;
  padding: 0 var(--vr-space-2) 0 var(--vr-space-3);
  font-size: var(--vr-font-size-xs);
}

.summary {
  flex: none;
  color: var(--vr-color-text-muted);
  white-space: nowrap;
}

.count {
  color: var(--vr-color-text);
  font-weight: 500;
}

.toolbar > .group:not([role='group']) {
  gap: var(--vr-space-2);
}

.reviewed-count {
  flex: none;
}

.nowrap {
  white-space: nowrap;
}

@container diff-toolbar (max-width: 760px) {
  .toolbar .tool-label {
    display: none;
  }
}

.dir {
  color: var(--vr-color-text-muted);
}

.counts {
  flex: none;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
}

.add {
  color: var(--vr-color-success);
}

.del {
  color: var(--vr-color-danger);
}

.mark {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: 16px;
  height: 16px;
  color: var(--vr-color-text-muted);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  background: var(--vr-color-chip-bg);
  border-radius: var(--vr-radius-sm);
}

.mark[data-status='added'] {
  color: var(--vr-color-success);
}

.mark[data-status='deleted'] {
  color: var(--vr-color-danger);
}

.mark[data-status='renamed'] {
  color: var(--vr-color-conflict);
}

.main {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}

@container diff-toolbar (max-width: 700px) {
  :root:not([data-vr-viewport='phone']) .toolbar :deep(.git-step .full) {
    display: none;
  }

  :root:not([data-vr-viewport='phone']) .toolbar :deep(.git-step .short) {
    display: inline;
  }
}

@container diff-toolbar (max-width: 600px) {
  :root:not([data-vr-viewport='phone']) .toolbar :deep(.git-step .short) {
    display: none;
  }

  :root:not([data-vr-viewport='phone']) .toolbar :deep(.git-step .glyph) {
    display: block;
  }

  :root:not([data-vr-viewport='phone']) .toolbar :deep(.git-step > .run) {
    padding: 0 8px;
  }
}

.toolbar {
  container: diff-toolbar / inline-size;
  display: flex;
  flex: none;
  flex-wrap: nowrap;
  align-items: center;
  gap: var(--vr-space-3);
  min-height: 40px;
  box-sizing: border-box;
  padding: 0 var(--vr-space-2) 0 var(--vr-space-3);
  font-size: var(--vr-font-size-xs);
  border-bottom: 1px solid var(--vr-color-border);
}

:root[data-vr-viewport='phone'] .toolbar {
  flex-wrap: wrap;
  gap: var(--vr-space-1) var(--vr-space-3);
  padding-block: var(--vr-space-1);
}

.spacer {
  flex: 1;
}

.group {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-1);
}

.files {
  position: relative;
  flex: 1;
  min-height: 0;
  overflow: auto;
  background: var(--vr-color-surface-sunken);
}

.state {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  align-items: center;
  justify-content: center;
  height: 100%;
  min-height: 160px;
  padding: var(--vr-space-6);
  text-align: center;
}

.state-text {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-sm);
}

.state-actions {
  display: flex;
  gap: var(--vr-space-2);
}

.state-actions:empty {
  display: none;
}

.file {
  border-bottom: 1px solid var(--vr-color-border);
}

.file-head {
  position: sticky;
  top: 0;
  z-index: 2;
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  height: 36px;
  box-sizing: border-box;
  padding: 0 var(--vr-space-3) 0 6px;
  background: var(--vr-color-surface);
  border-bottom: 1px solid var(--vr-color-border);
  cursor: pointer;
  user-select: none;
}

.file-head:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: -2px;
}

.chev {
  flex: none;
  color: var(--vr-color-text-subtle);
}

.pill {
  flex: none;
}

.path {
  flex: 0 1 auto;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
}

.file-note {
  margin: 0;
  padding: var(--vr-space-3);
  color: var(--vr-color-text-muted);
}
</style>
