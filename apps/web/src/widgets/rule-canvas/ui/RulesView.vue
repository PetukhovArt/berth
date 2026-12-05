<script setup lang="ts">
import { computed, defineAsyncComponent, shallowRef, useTemplateRef, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { groupRules, liveRun, paintOf, runTone, stepAt, stoppedAt, type RuleRun, type ShownRule, type StepState } from '../../../entities/rule';
import { useHubAdmin } from '../../../entities/session';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Minus, Plus, RefreshCw, Scan } from '../../../shared/ui/icons';
import { useIsPhone, VButton, VDialog, VMessage, VSelectButton, VToggleSwitch, vTooltip } from '../../../shared/ui/kit';
import { LEGEND, RUN_COLOR, runStatusKey, STATE_COLOR, STATE_ICON } from '../lib/look';
import { useRuleCanvas } from '../model/canvas';
import RuleDetail from './RuleDetail.vue';
import RuleList from './RuleList.vue';

const RuleCanvas = defineAsyncComponent(() => import('./RuleCanvas.vue'));

const props = defineProps<{ panel?: DockviewPanelApi }>();
const { t, formatTime } = useI18n();
const phone = useIsPhone();
const { canvases, failure, loading, updatedAt, behind, scope: canvasScope, refresh } = useRuleCanvas(props.panel);
const { me, admin } = useHubAdmin();

const scope = shallowRef<'near' | 'all'>('near');
const selected = shallowRef<string | null>(null);
const run = shallowRef<string | null>(null);
const follow = shallowRef(true);
const canvas = useTemplateRef<{ zoom: number; zoomIn: () => void; zoomOut: () => void; fit: () => void }>('canvas');

const scopeOptions = computed(() => [
  { value: 'near', label: t('rules.filter.near'), title: t('rules.filter.nearTitle'), testId: 'rules-filter-near' },
  { value: 'all', label: t('rules.filter.all'), title: t('rules.filter.allTitle'), testId: 'rules-filter-all' },
]);

const shown = computed(() => (canvases.value ? groupRules(canvases.value, scope.value === 'all') : { groups: [], links: [] }));
const allRules = computed(() => (canvases.value ? groupRules(canvases.value, true).groups.flatMap((group) => group.rules) : []));
const rule = computed<ShownRule | null>(() => shown.value.groups.flatMap((group) => group.rules).find((each) => each.key === selected.value) ?? null);
const pickedRun = computed(() => rule.value?.runs.find((each) => each.id === run.value) ?? null);
const paint = computed(() => (rule.value ? paintOf(rule.value, pickedRun.value) : null));
const liveRuns = computed(() => {
  const found = new Map<string, RuleRun>();
  if (!follow.value) return found;
  for (const each of shown.value.groups.flatMap((group) => group.rules)) {
    const live = liveRun(each);
    if (live) found.set(each.key, live);
  }
  return found;
});
const followed = computed(() => (rule.value && !pickedRun.value ? (liveRuns.value.get(rule.value.key) ?? null) : null));
const liveElsewhere = computed(() => {
  const live = rule.value ? liveRun(rule.value) : null;
  return live && pickedRun.value && live.id !== pickedRun.value.id ? live : null;
});
const paints = computed(() => {
  const all = new Map<string, Map<string, StepState>>();
  for (const each of shown.value.groups.flatMap((group) => group.rules)) {
    const live = liveRuns.value.get(each.key);
    const own = each.key === selected.value && pickedRun.value ? paint.value : live ? paintOf(each, live) : null;
    if (own) all.set(each.key, own);
  }
  return all;
});
const live = computed(() => new Set([...liveRuns.value.keys()].filter((key) => !(key === selected.value && pickedRun.value))));
const fitKey = computed(() => `${canvasScope.value ?? ''}|${scope.value}`);
const team = computed(() => canvases.value?.team ?? null);
const teamError = computed(() => team.value?.error ?? null);

watch(selected, () => (run.value = null));
watch(rule, (value) => {
  if (!value) selected.value = null;
});

function ownerOf(value: ShownRule): string {
  if (value.hub === 'personal' || value.owner === me.value?.id) return t('rules.detail.you');
  return admin.value?.members.find((member) => member.id === value.owner)?.name ?? value.owner.slice(0, 8);
}

function select(key: string) {
  selected.value = selected.value === key && !phone.value ? null : key;
}

const sheetOpen = computed({
  get: () => phone.value && rule.value !== null,
  set: (open: boolean) => {
    if (!open) selected.value = null;
  },
});

const stopped = computed(() => {
  const at = pickedRun.value ? stoppedAt(pickedRun.value) : null;
  return at && rule.value ? (stepAt(rule.value.ast, at)?.kind ?? at) : null;
});
const followedLine = computed(() => {
  const current = followed.value;
  if (!current || !rule.value) return '';
  const at = stoppedAt(current);
  const step = at ? stepAt(rule.value.ast, at) : null;
  const time = formatTime(current.created_at);
  if (step?.kind === 'ask') return t('rules.live.ask', { text: step.detail });
  return step ? t('rules.live.at', { time, step: [step.kind, step.detail].filter(Boolean).join(' ') }) : t('rules.live.run', { time });
});
const pickedStatus = computed(() => {
  const key = pickedRun.value ? runStatusKey(pickedRun.value.status) : null;
  return key ? t(`rules.runStatus.${key}`) : (pickedRun.value?.status ?? '');
});
</script>

<template>
  <div class="rules" data-testid="rules-view">
    <div class="toolbar vr-toolbar">
      <span class="title vr-wide-only">{{ t('rules.title') }}</span>
      <span class="subtle vr-wide-only">{{ t('rules.readOnly') }}</span>
      <VSelectButton v-model="scope" class="scope" :options="scopeOptions" :label="t('rules.filter.label')" data-testid="rules-filter" />
      <span class="spacer" />
      <span v-if="updatedAt" class="subtle info vr-wide-only" data-testid="rules-updated">
        <template v-if="team">{{ t('rules.teamHub', { url: team.url }) }} · </template>{{ t('rules.updated', { time: formatTime(updatedAt) }) }}
      </span>
      <span v-tooltip="t('rules.live.follow')" class="follow">
        <VToggleSwitch v-model="follow" input-id="rules-follow" :aria-label="t('rules.live.follow')" data-testid="rules-follow" />
        <label class="vr-wide-only" for="rules-follow">{{ t('rules.live.follow') }}</label>
      </span>
      <div v-if="!phone" class="zoom">
        <VButton v-tooltip="t('rules.zoomOut')" text severity="secondary" size="small" :aria-label="t('rules.zoomOut')" data-testid="rules-zoom-out" @click="canvas?.zoomOut()">
          <template #icon><Minus :size="14" /></template>
        </VButton>
        <span class="zoom-value" data-testid="rules-zoom">{{ canvas?.zoom ?? 100 }}%</span>
        <VButton v-tooltip="t('rules.zoomIn')" text severity="secondary" size="small" :aria-label="t('rules.zoomIn')" data-testid="rules-zoom-in" @click="canvas?.zoomIn()">
          <template #icon><Plus :size="14" /></template>
        </VButton>
        <VButton v-tooltip="t('rules.fit')" text severity="secondary" size="small" :aria-label="t('rules.fit')" data-testid="rules-fit" @click="canvas?.fit()">
          <template #icon><Scan :size="14" /></template>
        </VButton>
      </div>
      <VButton severity="secondary" size="small" :label="phone ? undefined : t('rules.refresh')" :aria-label="t('rules.refresh')" :loading="loading" data-testid="rules-refresh" @click="refresh()">
        <template #icon><RefreshCw :size="13" /></template>
      </VButton>
    </div>
    <div v-if="failure || teamError !== null || (canvases && !team) || (phone && behind && canvases)" class="notices">
      <VMessage v-if="failure" severity="error" size="small" data-testid="rules-failed">{{ t('rules.failed', { message: failure }) }}</VMessage>
      <VMessage v-if="phone && behind && canvases" severity="warn" size="small" data-testid="rules-behind">{{ t('rules.live.behind') }}</VMessage>
      <VMessage v-if="teamError !== null" severity="warn" size="small" data-testid="rules-team-error">{{ t('rules.empty.team', { message: teamError }) }}</VMessage>
      <p v-else-if="canvases && !team" class="subtle note" data-testid="rules-no-team">{{ t('rules.empty.noTeam') }}</p>
    </div>
    <div v-if="canvases && !shown.groups.length" class="empty" data-testid="rules-empty">
      <p class="empty-title">{{ allRules.length ? t('rules.empty.near') : t('rules.empty.title') }}</p>
      <p v-if="!allRules.length" class="subtle">{{ t('rules.empty.hint') }}</p>
    </div>
    <div v-else-if="phone" class="phone-body">
      <RuleList :groups="shown.groups" :selected="selected" :live="liveRuns" @open="select" />
      <VDialog v-model:visible="sheetOpen" modal dismissable-mask :show-header="false" :draggable="false" class="rule-sheet" data-testid="rule-sheet">
        <RuleDetail v-if="rule" :rule="rule" :owner="ownerOf(rule)" :run="run" :followed="followed?.id ?? null" steps @close="selected = null" @pick="run = $event" />
      </VDialog>
    </div>
    <div v-else-if="canvases" class="desk">
      <div class="stage">
        <RuleCanvas ref="canvas" :groups="shown.groups" :links="shown.links" :selected="selected" :paints="paints" :live="live" :fit-key="fitKey" @select="select" />
        <div v-if="behind" class="run-bar behind" role="status" data-testid="rules-behind">
          <RefreshCw :size="13" />
          <span>{{ t('rules.live.behind') }}</span>
        </div>
        <div v-else-if="pickedRun && paint" class="run-bar" data-testid="rules-run-bar">
          <span class="run-status" :style="{ color: RUN_COLOR[runTone(pickedRun)] }"><span class="dot" />{{ pickedStatus }}</span>
          <span>{{ stopped ? t('rules.run.stoppedAt', { time: formatTime(pickedRun.created_at), step: stopped }) : t('rules.run.at', { time: formatTime(pickedRun.created_at) }) }}</span>
          <span v-if="liveElsewhere" class="muted">· {{ t('rules.live.elsewhere', { time: formatTime(liveElsewhere.created_at) }) }}</span>
          <VButton v-if="liveElsewhere" text size="small" :label="t('rules.live.show')" data-testid="rules-run-show-live" @click="run = liveElsewhere.id" />
          <VButton text size="small" :label="t('rules.run.clear')" data-testid="rules-run-clear" @click="run = null" />
        </div>
        <div v-else-if="followed" class="run-bar" role="status" data-testid="rules-live-bar">
          <span class="run-status" :style="{ color: RUN_COLOR.running }"><span class="dot" />{{ t('rules.runStatus.live') }}</span>
          <span>{{ followedLine }}</span>
        </div>
        <div v-if="paints.size" class="legend" :aria-label="t('rules.legend')" data-testid="rules-legend">
          <span v-for="state in LEGEND" :key="state" class="legend-item">
            <component :is="STATE_ICON[state]" :size="12" :stroke-width="2.2" :style="{ color: STATE_COLOR[state] }" />{{ t(`rules.state.${state}`) }}
          </span>
        </div>
      </div>
      <RuleDetail v-if="rule" class="side" :rule="rule" :owner="ownerOf(rule)" :run="run" :followed="followed?.id ?? null" @close="selected = null" @pick="run = $event" />
    </div>
  </div>
</template>

<style scoped>
.rules {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
  background: var(--vr-color-canvas);
}

.toolbar {
  flex: none;
  gap: 10px;
  min-height: 44px;
  padding: 0 12px 0 var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
  background: var(--vr-color-surface);
}

.title {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.subtle {
  margin: 0;
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-xs);
}

.spacer {
  flex: 1;
}

.info {
  overflow: hidden;
  min-width: 0;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.follow {
  display: inline-flex;
  flex: none;
  align-items: center;
  gap: 6px;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  white-space: nowrap;
}

.zoom {
  display: flex;
  flex: none;
  align-items: center;
  gap: 2px;
}

.zoom-value {
  width: 3.4em;
  color: var(--vr-color-text-muted);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
  text-align: center;
}

.notices {
  display: flex;
  flex: none;
  flex-direction: column;
  gap: 6px;
  padding: var(--vr-space-2) var(--vr-space-4);
  border-bottom: 1px solid var(--vr-color-border);
  background: var(--vr-color-surface);
}

.empty {
  display: flex;
  flex: 1;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-6);
  text-align: center;
}

.empty-title {
  margin: 0;
  font-size: var(--vr-font-size-label);
  font-weight: 600;
}

.phone-body {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
}

.desk {
  display: flex;
  flex: 1;
  min-height: 0;
}

.stage {
  position: relative;
  flex: 1;
  min-width: 0;
}

.side {
  flex: none;
  width: 400px;
  max-width: 45%;
  border-left: 1px solid var(--vr-color-border);
}

.run-bar,
.legend {
  position: absolute;
  left: 12px;
  z-index: 5;
  display: flex;
  align-items: center;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  background: var(--vr-color-surface-raised);
  box-shadow: var(--vr-shadow-card);
  font-size: var(--vr-font-size-xs);
}

.run-bar {
  top: 10px;
  gap: var(--vr-space-2);
  padding: 2px 4px 2px 10px;
}

.behind {
  padding: 6px 10px;
  color: var(--vr-status-feedback);
}

.muted {
  color: var(--vr-color-text-muted);
}

.legend {
  bottom: 12px;
  gap: 12px;
  padding: 6px 12px;
  color: var(--vr-color-text-muted);
}

.legend-item,
.run-status {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  white-space: nowrap;
}

.dot {
  width: 6px;
  height: 6px;
  border-radius: var(--vr-radius-full);
  background: currentcolor;
}

:root[data-vr-viewport='phone'] .toolbar {
  padding: var(--vr-space-2) var(--vr-space-4);
}

:root[data-vr-viewport='phone'] .scope {
  flex: 1;
}
</style>
