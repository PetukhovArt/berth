<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { CheckCircle2, Minus, RefreshCw } from '../../../shared/ui/icons';
import { VButton, VCheckbox, VDialog, VMessage, VMiddleTruncate, VTag, vTooltip } from '../../../shared/ui/kit';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { candidates, cleanupDiff, cleanupOpen, measureSizes, removeCandidates, removeResults as results, removing, scanError, scanned, scanNow, scanning, sizes, type Candidate } from '../model/state';

const { t, formatRelative, formatBytes, formatNumber } = useI18n();

const selected = shallowRef<ReadonlySet<string>>(new Set());
const decided = new Set<string>();
const deleteBranch = shallowRef(false);
const busy = computed(() => removing.value !== null);
const hasList = computed(() => candidates.value.length > 0);
const diffs = shallowRef<ReadonlyMap<string, string>>(new Map());

const groups = computed(() => {
  const out = new Map<string, { id: string; name: string; base: string | null; items: Candidate[] }>();
  for (const candidate of candidates.value) {
    const group = out.get(candidate.projectId) ?? { id: candidate.projectId, name: candidate.projectName, base: candidate.base, items: [] };
    group.items.push(candidate);
    out.set(candidate.projectId, group);
  }
  return [...out.values()];
});

const notes = computed(() => {
  const out = new Map<string, string[]>();
  for (const project of scanned.value?.projects ?? []) {
    const list: string[] = [];
    if (project.error) list.push(project.error);
    if (!project.base) list.push(t('cleanup.noBase'));
    else if (!project.fetched) list.push(t('cleanup.noFetch'));
    out.set(project.id, list);
  }
  return out;
});

const picked = computed(() => candidates.value.filter((candidate) => selected.value.has(candidate.key)));
const failures = computed(() => results.value.filter((result) => result.error));
const removedCount = computed(() => results.value.filter((result) => !result.error).length);

watch(
  candidates,
  (list) => {
    const next = new Set<string>();
    for (const candidate of list) {
      const preChecked = candidate.category === 'safe' || candidate.category === 'orphan';
      if (decided.has(candidate.key) ? selected.value.has(candidate.key) : preChecked) next.add(candidate.key);
    }
    selected.value = next;
  },
  { immediate: true },
);

watch(
  cleanupOpen,
  (open) => {
    if (!open) return;
    if (!scanned.value) void scanNow();
    else measureSizes();
  },
  { immediate: true },
);

function toggle(key: string, on: boolean) {
  decided.add(key);
  const next = new Set(selected.value);
  if (on) next.add(key);
  else next.delete(key);
  selected.value = next;
}

function requestLabel(candidate: Candidate): string {
  const request = candidate.scan?.request;
  if (!request) return '';
  return request.kind === 'gitlab' ? `MR !${request.number}` : `PR #${request.number}`;
}

function reasonOf(candidate: Candidate): string {
  if (candidate.orphan) return t(`cleanup.reason.${candidate.orphan.kind}`);
  const scan = candidate.scan;
  if (!scan) return '';
  switch (scan.reason) {
    case 'request_merged':
    case 'request_closed':
      return t(`cleanup.reason.${scan.reason}`, { request: requestLabel(candidate) });
    case 'merged':
      return t('cleanup.reason.merged', { base: candidate.base ?? '' });
    case 'stale':
      return t('cleanup.reason.stale', { days: scan.idleDays ?? 0 });
    default:
      return t(`cleanup.reason.${scan.reason}`);
  }
}

function detailsOf(candidate: Candidate): string[] {
  const scan = candidate.scan;
  if (!scan) return [];
  const out: string[] = [];
  if (scan.live) out.push(t('cleanup.live'));
  if (scan.changes) out.push(t('cleanup.changesCount', { count: scan.changes }));
  if (scan.untracked) out.push(t('cleanup.untrackedCount', { count: scan.untracked }));
  if (scan.inProgress) out.push(t('cleanup.inProgress'));
  return out;
}

function sizeOf(candidate: Candidate): string {
  if (candidate.scan?.reason === 'missing') return '';
  const size = sizes.value.get(candidate.path);
  if (size === undefined) return t('cleanup.sizing');
  return size < 1024 * 1024 ? formatNumber(Math.max(1, Math.ceil(size / 1024)), { style: 'unit', unit: 'kilobyte', unitDisplay: 'short' }) : formatBytes(size);
}

async function toggleDiff(candidate: Candidate) {
  const next = new Map(diffs.value);
  if (next.has(candidate.key)) {
    next.delete(candidate.key);
    diffs.value = next;
    return;
  }
  try {
    next.set(candidate.key, await cleanupDiff(candidate.path));
  } catch (error) {
    next.set(candidate.key, error instanceof Error ? error.message : String(error));
  }
  diffs.value = new Map(next);
}

function lineKind(line: string): string {
  if (line.startsWith('+') && !line.startsWith('+++')) return 'add';
  if (line.startsWith('-') && !line.startsWith('---')) return 'del';
  if (line.startsWith('@@')) return 'hunk';
  return '';
}

const chipSeverity = (category: string) => (category === 'safe' ? 'success' : category === 'changes' ? 'warn' : category === 'orphan' ? undefined : 'secondary');

function removeSelected() {
  void removeCandidates(picked.value, deleteBranch.value);
}
</script>

<template>
  <VDialog
    :visible="cleanupOpen"
    modal
    :aria-label="t('cleanup.title')"
    :style="{ width: '56rem', maxWidth: '95vw' }"
    data-testid="cleanup-dialog"
    @update:visible="cleanupOpen = $event"
  >
    <template #header>
      <span class="p-dialog-title">{{ t('cleanup.title') }}</span>
      <VButton v-if="busy" v-tooltip="t('cleanup.hide')" class="hide" text size="small" severity="secondary" :aria-label="t('cleanup.hide')" data-testid="cleanup-hide" @mousedown.stop @click="cleanupOpen = false">
        <template #icon><Minus :size="18" /></template>
      </VButton>
    </template>
    <div class="top">
      <p v-if="hasList" class="intro">{{ t('cleanup.intro') }}</p>
      <span class="when">
        <span v-if="scanned">{{ t('cleanup.scannedAt', { when: formatRelative(scanned.at) }) }}</span>
        <VButton v-tooltip="t('cleanup.rescan')" class="icon" text severity="secondary" size="small" :aria-label="t('cleanup.rescan')" :disabled="scanning || busy" data-testid="cleanup-rescan" @click="scanNow">
          <template #icon><RefreshCw :size="14" :class="{ spin: scanning }" /></template>
        </VButton>
      </span>
    </div>
    <VMessage v-if="scanError" severity="error" size="small" data-testid="cleanup-error">{{ scanError }}</VMessage>
    <p v-if="scanning && !candidates.length" class="state" role="status">{{ t('cleanup.scanning') }}</p>
    <div v-else-if="!hasList && !scanError" class="empty" role="status" data-testid="cleanup-empty">
      <CheckCircle2 :size="28" />
      <strong class="empty-title">{{ t('cleanup.empty') }}</strong>
      <span>{{ t('cleanup.emptyHint') }}</span>
    </div>
    <section v-for="group in groups" :key="group.id" class="group" data-testid="cleanup-group" :data-project="group.name">
      <h3 class="project">
        {{ group.name }}
        <span v-for="note in notes.get(group.id) ?? []" :key="note" class="note">{{ note }}</span>
      </h3>
      <ul class="list">
        <li v-for="candidate in group.items" :key="candidate.key" class="row" data-testid="cleanup-row" :data-category="candidate.category" :data-path="candidate.path" :data-name="candidate.name">
          <label class="main">
            <VCheckbox
              :model-value="selected.has(candidate.key)"
              :disabled="busy"
              :aria-label="candidate.name"
              data-testid="cleanup-check"
              @update:model-value="toggle(candidate.key, $event === true)"
            />
            <VMiddleTruncate v-tooltip="candidate.path" class="name" :text="candidate.name" />
            <VTag class="chip" :value="t(`cleanup.category.${candidate.category}`)" :severity="chipSeverity(candidate.category)" rounded :data-category="candidate.category" />
            <span v-tooltip="reasonOf(candidate)" class="reason" data-testid="cleanup-reason">{{ reasonOf(candidate) }}</span>
            <span class="size" data-testid="cleanup-size">{{ sizeOf(candidate) }}</span>
            <span v-if="detailsOf(candidate).length" class="details">
              <span v-for="detail in detailsOf(candidate)" :key="detail" class="detail">{{ detail }}</span>
            </span>
          </label>
          <VButton v-if="candidate.category === 'changes'" class="link" text size="small" :label="diffs.has(candidate.key) ? t('cleanup.hideDiff') : t('cleanup.showDiff')" data-testid="cleanup-diff" @click="toggleDiff(candidate)" />
          <pre v-if="diffs.has(candidate.key)" class="diff" data-testid="cleanup-diff-text"><span v-for="(line, index) in (diffs.get(candidate.key) ?? '').split('\n')" :key="index" :data-kind="lineKind(line)">{{ line }}
</span></pre>
        </li>
      </ul>
    </section>
    <VMessage v-if="removedCount && !busy" severity="success" size="small" data-testid="cleanup-removed">{{ t('cleanup.removed', { count: removedCount }) }}</VMessage>
    <VMessage v-for="failure in failures" :key="failure.key" severity="error" size="small" data-testid="cleanup-failure">{{ t('cleanup.failed', { name: failure.name, message: failure.error ?? '' }) }}</VMessage>
    <template #footer>
      <DialogActions :confirm-label="hasList ? t('cleanup.removeSelected') : undefined" danger focus="cancel" :busy="busy" :disabled="!picked.length || scanning" cancel-testid="cleanup-cancel" confirm-testid="cleanup-remove" @cancel="cleanupOpen = false" @confirm="removeSelected">
        <template v-if="hasList" #start>
          <VCheckbox v-model="deleteBranch" class="branch" :label="t('cleanup.deleteBranch')" :disabled="busy" data-testid="cleanup-delete-branch" />
          <span class="progress" role="status">{{ removing ? t('cleanup.removing', { name: removing.name }) : t('cleanup.selected', { count: picked.length }) }}</span>
        </template>
      </DialogActions>
    </template>
  </VDialog>
</template>

<style scoped>
.top {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: var(--vr-space-3);
  margin-bottom: var(--vr-space-2);
}

.intro {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
}

.when {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}

.icon {
  width: 22px;
  height: 22px;
}

.hide {
  margin-left: auto;
}

.spin {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

.state {
  margin: 0;
  color: var(--vr-color-text-muted);
}

.empty {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--vr-space-1);
  padding: var(--vr-space-6) 0;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
  text-align: center;
}

.empty-title {
  font-weight: 600;
  color: var(--vr-color-text);
}

.group + .group {
  margin-top: var(--vr-space-3);
}

.project {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  gap: var(--vr-space-2);
  margin: 0 0 var(--vr-space-1);
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.note {
  font-size: var(--vr-font-size-2xs);
  font-weight: 400;
  color: var(--vr-color-text-muted);
}

.list {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin: 0;
  padding: 0;
  list-style: none;
}

.row {
  padding: var(--vr-space-1) var(--vr-space-2);
  border-radius: var(--vr-radius-sm);
}

.row:hover {
  background: var(--vr-color-nav-hover);
}

.main {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) 7.5rem 12rem 4.5rem;
  align-items: center;
  column-gap: var(--vr-space-2);
  min-width: 0;
  cursor: pointer;
}

.name {
  grid-column: 2;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
}

.chip {
  grid-column: 3;
  justify-self: end;
  padding: 0 var(--vr-space-1);
  font-size: var(--vr-font-size-2xs);
  font-weight: 400;
}

.reason,
.detail {
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}

.reason {
  grid-column: 4;
  min-width: 0;
  overflow: hidden;
  text-align: right;
  white-space: nowrap;
  text-overflow: ellipsis;
}

.details {
  display: flex;
  grid-column: 2 / -1;
  flex-wrap: wrap;
  gap: 0 var(--vr-space-2);
}

.detail {
  color: var(--vr-color-conflict);
}

.size {
  grid-column: 5;
  font-size: var(--vr-font-size-2xs);
  font-variant-numeric: tabular-nums;
  text-align: right;
  color: var(--vr-color-text-muted);
}

:root[data-vr-viewport='phone'] .main {
  grid-template-columns: auto auto minmax(0, 1fr) auto;
}

:root[data-vr-viewport='phone'] .name {
  grid-column: 2 / 4;
}

:root[data-vr-viewport='phone'] .size {
  grid-column: 4;
}

:root[data-vr-viewport='phone'] .chip {
  grid-column: 2;
  grid-row: 2;
  justify-self: start;
}

:root[data-vr-viewport='phone'] .reason {
  grid-column: 3 / -1;
  grid-row: 2;
}

.link {
  margin: 2px 0 0 calc(13px + var(--vr-space-2));
  padding: 0;
  font-size: var(--vr-font-size-2xs);
}

.diff {
  max-height: 18rem;
  margin: var(--vr-space-1) 0 0;
  padding: var(--vr-space-2);
  overflow: auto;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  white-space: pre;
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
}

.diff [data-kind='add'] {
  color: var(--vr-color-success);
}

.diff [data-kind='del'] {
  color: var(--vr-color-danger);
}

.diff [data-kind='hunk'] {
  color: var(--vr-color-accent);
}

.branch {
  margin-right: auto;
  font-size: var(--vr-font-size-xs);
}

.progress {
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}
</style>
