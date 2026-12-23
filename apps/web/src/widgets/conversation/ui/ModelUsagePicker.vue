<script setup lang="ts">
import { tierOfModel, type ModelTier } from '../../../shared/lib/model-catalog/tier';
import { computed, nextTick, onBeforeUnmount, shallowRef, useId, useTemplateRef, watch, type ComponentPublicInstance } from 'vue';
import { hasReportedLimit, limitDurationLabel, type LimitWindow } from '../../../entities/subscription-limits';
import { HarnessIcon, type AcpConfigOption } from '../../../entities/session';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import { Activity, ArrowLeft, Check, ChevronDown, ChevronRight, Info, Search, Waypoints, X } from '../../../shared/ui/icons';
import { isMotionEnabled, useIsPhone, VButton, VInputText, VPopover, vTooltip } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';

const props = defineProps<{
  modelOption: AcpConfigOption;
  effortOption?: AcpConfigOption;
  orchestratorPlannerOption?: AcpConfigOption;
  orchestratorExecutorOption?: AcpConfigOption;
  provider?: string | null;
  providerLabel?: string;
  limits: readonly LimitWindow[];
  phone?: boolean;
  narrow?: boolean;
}>();

const emit = defineEmits<{
  pickModelEffort: [modelValue: string, effortValue?: string];
  pickEffort: [effortValue: string];
  pickOption: [id: string, value: string];
}>();

const { t, formatNumber, formatDate } = useI18n();
const isPhone = useIsPhone();
const useSheet = computed(() => Boolean(props.phone || isPhone.value));

type FlyoutTarget = { kind: 'model'; value: string } | { kind: 'usage' } | null;
type SheetView = { view: 'root' } | { view: 'effort'; value: string } | { view: 'orchestrator'; value: string } | { view: 'usage' };

const EFFORT_SHORT: Readonly<Record<string, PlainKey>> = {
  low: 'chat.quick.effortShort.low',
  medium: 'chat.quick.effortShort.medium',
  high: 'chat.quick.effortShort.high',
  xhigh: 'chat.quick.effortShort.extraHigh',
  max: 'chat.quick.effortShort.max',
};

const EFFORT_DESC: Readonly<Record<string, PlainKey>> = {
  low: 'chat.modelPicker.effortDesc.low',
  medium: 'chat.modelPicker.effortDesc.medium',
  high: 'chat.modelPicker.effortDesc.high',
  xhigh: 'chat.modelPicker.effortDesc.xhigh',
  max: 'chat.modelPicker.effortDesc.max',
  ultra: 'chat.modelPicker.effortDesc.ultra',
  persistent: 'chat.modelPicker.effortDesc.persistent',
};

const triggerId = useId();
const listId = useId();
const trigger = useTemplateRef<ComponentPublicInstance | HTMLButtonElement>('trigger');
const triggerEl = () => (trigger.value instanceof HTMLElement ? trigger.value : ((trigger.value?.$el as HTMLElement | undefined) ?? null));
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
const shellEl = useTemplateRef<HTMLElement>('shellEl');
const cardEl = useTemplateRef<HTMLElement>('cardEl');
const listEl = useTemplateRef<HTMLElement>('listEl');
const flyoutEl = useTemplateRef<HTMLElement>('flyoutEl');
const searchEl = useTemplateRef<ComponentPublicInstance | HTMLInputElement>('searchEl');
const searchInputEl = () => (searchEl.value instanceof HTMLElement ? searchEl.value : ((searchEl.value?.$el as HTMLElement | undefined) ?? null));
const sheetViewport = useTemplateRef<HTMLElement>('sheetViewport');

const popoverOpen = shallowRef(false);
const sheetOpen = shallowRef(false);
const searchQuery = shallowRef('');
const highlightIndex = shallowRef(0);
const flyoutTarget = shallowRef<FlyoutTarget>(null);
const flyoutClosing = shallowRef(false);
const flyoutSettled = shallowRef(false);
const flyoutFlipLeft = shallowRef(false);
const flyoutTop = shallowRef(0);
const pillTop = shallowRef(0);
const pillHeight = shallowRef(38);
const pillVisible = shallowRef(false);
const sheetStack = shallowRef<SheetView[]>([{ view: 'root' }]);
const sheetAnimDir = shallowRef<'right' | 'left' | 'none'>('none');
const triggerPulse = shallowRef(false);

let hoverTimer: ReturnType<typeof setTimeout> | undefined;
let closeTimer: ReturnType<typeof setTimeout> | undefined;
let flyoutExitTimer: ReturnType<typeof setTimeout> | undefined;
let pulseTimer: ReturnType<typeof setTimeout> | undefined;
let dragStartY: number | null = null;
let dragPointerId: number | null = null;
let dragDelta = 0;
let lastTouchToggleAt = 0;

function clearTimers() {
  clearTimeout(hoverTimer);
  clearTimeout(closeTimer);
  clearTimeout(flyoutExitTimer);
  clearTimeout(pulseTimer);
}
onBeforeUnmount(clearTimers);

const normal = (value: string) => value.toLowerCase().replace(/[^a-z0-9]/g, '');

function isOrchestrator(value: string, name: string): boolean {
  const words = `${value} ${name}`.toLowerCase().split(/[^a-z0-9]+/);
  return words.includes('orchestrator');
}

function vendorOf(value: string, name: string): string {
  const s = `${value} ${name}`.toLowerCase();
  if (s.includes('gemini') || s.includes('antigravity') || s.includes('agy')) return 'antigravity';
  if (s.includes('claude') || s.includes('opus') || s.includes('sonnet') || s.includes('haiku') || s.includes('fable')) return 'claude';
  if (s.includes('gpt') || s.includes('codex') || s.includes('astra') || s.includes('luna') || s.includes('terra') || s.includes('sol')) return 'codex';
  if (s.includes('grok')) return 'grok';
  const base = (props.provider ?? '').toLowerCase().replace(/^acp:/, '').replace(/-profile-.+$/, '');
  return base || 'acp';
}

function shortModelName(name: string): string {
  return name.replace(/\s*\([^()]*\)$/, '') || name;
}

function compactModelName(name: string): string {
  const base = shortModelName(name);
  return base.match(/^(?:Gemini|Claude)(?:\s+\d+(?:\.\d+)?)?\s+([\p{L}\d-]+)/iu)?.[1]
    ?? base.match(/^GPT-[\d.]+-([\p{L}\d-]+)/iu)?.[1]
    ?? base;
}

function effortLabelOf(value: string, short = false): string {
  if (value.toLowerCase() === 'xhigh') return t('chat.quick.effortShort.extraHigh');
  if (short) {
    const k = EFFORT_SHORT[value.toLowerCase()];
    if (k) return t(k);
  }
  const choice = props.effortOption?.choices.find((c) => c.value === value);
  if (choice?.name) return choice.name.charAt(0).toUpperCase() + choice.name.slice(1);
  return value.charAt(0).toUpperCase() + value.slice(1);
}

function effortDescOf(value: string): string {
  const key = EFFORT_DESC[value.toLowerCase()];
  return key ? t(key) : '';
}

function claudeModelName(text?: string | null): string | undefined {
  const match = text?.trim().match(/^(?:Claude[\s-]+)?(Opus|Sonnet|Haiku|Fable|Mythos)\b(?:[\s-]+(\d+(?:[.-]\d{1,2}\b)*))?/i);
  if (!match) return;
  const family = match[1]!;
  const name = family.charAt(0).toUpperCase() + family.slice(1).toLowerCase();
  return match[2] ? `${name} ${match[2].replaceAll('-', '.')}` : name;
}

const defaultModelName = computed(() => {
  const defaultChoice = props.modelOption.choices.find((choice) => choice.value === 'default');
  const advertised = defaultChoice?.description?.split(' · ', 1)[0]?.trim();
  if (!advertised) return;
  const name = claudeModelName(advertised);
  if (!name || name.includes(' ')) {
    return name ?? props.modelOption.choices.find((choice) => choice.value !== 'default' && choice.name === advertised)?.name;
  }
  for (const choice of props.modelOption.choices) {
    if (choice.value === 'default') continue;
    for (const text of [choice.name, choice.description, choice.value]) {
      const variant = claudeModelName(text);
      if (variant?.startsWith(`${name} `)) return variant;
    }
  }
  return name;
});

type EnrichedChoice = {
  value: string;
  label: string;
  shortLabel: string;
  description: string | null;
  vendor: string;
  orchestrator: boolean;
  tier: ModelTier | null;
  efforts: readonly string[];
  hasSub: boolean;
};

type RoleEffortEntry = {
  effortKey: string;
  effortLabel: string;
  rawValue: string;
};

type RoleModelGroup = {
  baseName: string;
  vendor: string;
  efforts: RoleEffortEntry[];
};

function parseRoleOption(option?: AcpConfigOption): RoleModelGroup[] {
  if (!option?.choices.length) return [];
  const groups = new Map<string, RoleModelGroup>();
  for (const choice of option.choices) {
    const match = choice.name.match(/^(.*?)\s*\(([^()]+)\)$/);
    const baseName = (match?.[1] ?? choice.name).trim();
    const rawEffort = (match?.[2] ?? '').trim();
    const effortKey = normal(rawEffort) || normal(choice.value);
    const effortLabel = rawEffort || choice.name;
    let group = groups.get(baseName);
    if (!group) {
      group = {
        baseName,
        vendor: vendorOf(choice.description ?? '', baseName),
        efforts: [],
      };
      groups.set(baseName, group);
    }
    if (!group.efforts.some((e) => e.rawValue === choice.value)) {
      group.efforts.push({ effortKey, effortLabel, rawValue: choice.value });
    }
  }
  return [...groups.values()];
}

const plannerGroups = computed(() => parseRoleOption(props.orchestratorPlannerOption));
const executorGroups = computed(() => parseRoleOption(props.orchestratorExecutorOption));
const hasOrchestratorConfig = computed(() => plannerGroups.value.length > 0 || executorGroups.value.length > 0);

function activeRoleGroup(groups: RoleModelGroup[], option?: AcpConfigOption): RoleModelGroup | null {
  if (!groups.length) return null;
  const current = option?.current;
  if (current) {
    const found = groups.find((g) => g.efforts.some((e) => e.rawValue === current));
    if (found) return found;
  }
  return groups[0] ?? null;
}

function matchedPlannerGroup(choice: EnrichedChoice | null): RoleModelGroup | null {
  const groups = plannerGroups.value;
  if (!groups.length) return null;
  const hint = choice?.label.match(/\(([^()]+)\)$/)?.[1]?.trim().toLowerCase();
  if (hint) {
    const byHint = groups.find((g) => g.baseName.toLowerCase().includes(hint));
    if (byHint) return byHint;
  }
  return activeRoleGroup(groups, props.orchestratorPlannerOption);
}

const activeExecutorGroup = computed(() => activeRoleGroup(executorGroups.value, props.orchestratorExecutorOption));

function pickRoleEffort(option: AcpConfigOption | undefined, rawValue: string, presetChoice?: EnrichedChoice | null) {
  if (!option || rawValue === option.current) {
    if (presetChoice && presetChoice.value !== props.modelOption.current) {
      emit('pickModelEffort', presetChoice.value);
    }
    return;
  }
  emit('pickOption', option.id, rawValue);
  if (presetChoice && presetChoice.value !== props.modelOption.current) {
    emit('pickModelEffort', presetChoice.value);
  }
}

function pickExecutorGroup(group: RoleModelGroup) {
  const option = props.orchestratorExecutorOption;
  if (!option || !group.efforts.length) return;
  const currentEntry = executorGroups.value
    .flatMap((g) => g.efforts)
    .find((e) => e.rawValue === option.current);
  const exact = currentEntry && group.efforts.find((e) => e.effortKey === currentEntry.effortKey);
  const medium = group.efforts.find((e) => e.effortKey === 'medium');
  const target = exact ?? medium ?? group.efforts[0]!;
  if (target.rawValue !== option.current) {
    emit('pickOption', option.id, target.rawValue);
  }
}

function roleEffortShort(entry: RoleEffortEntry): string {
  const key = EFFORT_SHORT[entry.effortKey];
  return key ? t(key) : entry.effortLabel;
}

const allChoices = computed<EnrichedChoice[]>(() => {
  const hasExplicitPerModelEfforts = props.modelOption.choices.some((c) => (c.efforts?.length ?? 0) > 0);
  return props.modelOption.choices.map((choice) => {
    const label = choice.value === 'default' && defaultModelName.value
      ? `${choice.name} · ${defaultModelName.value}`
      : choice.name;
    const isCurrent = choice.value === props.modelOption.current;
    const orchestrator = isOrchestrator(choice.value, choice.name);
    const fromChoice = choice.efforts?.length ? choice.efforts : null;
    const fromFallbackOption = !orchestrator && (isCurrent || !hasExplicitPerModelEfforts) && props.effortOption?.choices.length
      ? props.effortOption.choices.map((e) => e.value)
      : null;
    const efforts = fromChoice ?? fromFallbackOption ?? [];
    return {
      value: choice.value,
      label,
      shortLabel: choice.value === 'default' && defaultModelName.value ? defaultModelName.value : shortModelName(choice.name),
      description: choice.description,
      vendor: vendorOf(choice.value, choice.name),
      orchestrator,
      tier: orchestrator ? null : tierOfModel(choice.value, label, choice.description),
      efforts,
      hasSub: orchestrator ? hasOrchestratorConfig.value : efforts.length > 0,
    };
  });
});

const needsSearch = computed(() => allChoices.value.length >= 10);

const filteredChoices = computed(() => {
  const q = searchQuery.value.trim().toLowerCase();
  if (!q || !needsSearch.value) return allChoices.value;
  return allChoices.value.filter((choice) =>
    choice.label.toLowerCase().includes(q)
    || choice.value.toLowerCase().includes(q)
    || (choice.tier && choice.tier.toLowerCase().includes(q)),
  );
});

const selectedChoice = computed(() =>
  allChoices.value.find((c) => c.value === props.modelOption.current) ?? allChoices.value[0],
);

const currentEffort = computed(() => props.effortOption?.current ?? '');
const currentEffortLabel = computed(() =>
  currentEffort.value ? effortLabelOf(currentEffort.value, Boolean(props.narrow || useSheet.value)) : '',
);

const triggerModelLabel = computed(() => {
  const ch = selectedChoice.value;
  if (!ch) return props.modelOption.current || props.modelOption.name;
  const display = ch.orchestrator ? ch.label : ch.shortLabel;
  return props.narrow || useSheet.value ? compactModelName(display) : display;
});

const triggerTitle = computed(() => {
  const parts = [props.modelOption.name, selectedChoice.value?.label ?? props.modelOption.current];
  if (currentEffort.value) parts.push(effortLabelOf(currentEffort.value, false));
  if (props.modelOption.applies === 'next_start') parts.push(t('chat.option.applyOnRestart'));
  return parts.filter(Boolean).join(' · ');
});

const triggerKey = computed(() => `${props.modelOption.current}:${currentEffort.value}`);
watch(triggerKey, (next, prev) => {
  if (!prev || prev === next || !isMotionEnabled()) return;
  triggerPulse.value = false;
  clearTimeout(pulseTimer);
  void nextTick(() => {
    triggerPulse.value = true;
    pulseTimer = setTimeout(() => { triggerPulse.value = false; }, 180);
  });
});

const reportedLimits = computed(() => props.limits.filter(hasReportedLimit));
const hasUsage = computed(() => reportedLimits.value.length > 0);

const activePoolKey = computed(() => {
  const model = normal(selectedChoice.value?.label ?? props.modelOption.current);
  if (!model || model === 'default') return undefined;
  return reportedLimits.value.find((row) => row.models.some((m) => normal(m) === model))?.group;
});

const usagePools = computed(() => {
  const map = new Map<string | null, LimitWindow[]>();
  for (const row of reportedLimits.value) {
    const list = map.get(row.group) ?? [];
    list.push(row);
    map.set(row.group, list);
  }
  return [...map.entries()].map(([group, rows]) => ({
    id: group ?? '__account',
    label: group?.replace(/ models$/i, '').replace(/ and /ig, ' / ') ?? t('chat.subscriptionLimits.account'),
    active: activePoolKey.value !== undefined ? group === activePoolKey.value : map.size === 1,
    rows,
  }));
});

function windowPercent(row: LimitWindow): number | null {
  if (row.remainingPercent != null) return Math.max(0, Math.min(100, row.remainingPercent));
  if (row.usedUsd != null && row.limitUsd != null && row.limitUsd > 0) {
    return Math.max(0, Math.min(100, ((row.limitUsd - row.usedUsd) / row.limitUsd) * 100));
  }
  return null;
}

function toneOf(pct: number | null): 'success' | 'warn' | 'danger' | 'info' {
  if (pct == null) return 'info';
  if (pct < 20) return 'danger';
  if (pct < 50) return 'warn';
  return 'success';
}

const tightestWindow = computed(() => {
  const preferred = usagePools.value.filter((p) => p.active);
  const scan = preferred.length ? preferred : usagePools.value;
  let best: { row: LimitWindow; pct: number } | null = null;
  for (const pool of scan) {
    for (const row of pool.rows) {
      const pct = windowPercent(row);
      if (pct == null) continue;
      if (!best || pct < best.pct) best = { row, pct };
    }
  }
  if (best) return best;
  const first = scan[0]?.rows[0];
  return first ? { row: first, pct: null } : null;
});

function formatUsd(value: number): string {
  return formatNumber(value, { style: 'currency', currency: 'USD' });
}

function durationLabel(row: LimitWindow): string {
  return limitDurationLabel(row, t);
}

function windowAmountText(row: LimitWindow): string {
  if (row.remainingPercent != null) {
    return row.remainingPercent > 0 && row.remainingPercent < 0.5 ? '<1%' : `${Math.round(row.remainingPercent)}%`;
  }
  if (row.usedUsd != null && row.limitUsd != null) {
    return `${formatUsd(row.usedUsd)} / ${formatUsd(row.limitUsd)}`;
  }
  if (row.usedUsd != null) return formatUsd(row.usedUsd);
  return '—';
}

function updatePillPosition(idx: number) {
  const list = listEl.value;
  if (!list) return;
  const row = list.querySelector<HTMLElement>(`.model-row[data-index="${idx}"]`);
  if (!row) {
    pillVisible.value = false;
    return;
  }
  pillTop.value = row.offsetTop;
  pillHeight.value = row.offsetHeight;
  pillVisible.value = true;
}

watch([highlightIndex, filteredChoices, popoverOpen], () => {
  if (!popoverOpen.value) return;
  void nextTick(() => updatePillPosition(highlightIndex.value));
});

const flyoutModel = computed(() => {
  const target = flyoutTarget.value;
  if (target?.kind !== 'model') return null;
  return allChoices.value.find((c) => c.value === target.value) ?? null;
});

const flyoutPanelKind = computed<'usage' | 'orchestrator' | 'effort' | null>(() => {
  const target = flyoutTarget.value;
  if (!target) return null;
  if (target.kind === 'usage') return 'usage';
  if (flyoutModel.value?.orchestrator && hasOrchestratorConfig.value) return 'orchestrator';
  if (flyoutModel.value) return 'effort';
  return null;
});

const flyoutPlannerGroup = computed(() => matchedPlannerGroup(flyoutModel.value));

function computeFlipLeft(panelKind: 'usage' | 'orchestrator' | 'effort') {
  const card = cardEl.value;
  if (!card) return;
  const rect = card.getBoundingClientRect();
  const width = panelKind === 'usage' ? 316 : panelKind === 'orchestrator' ? 304 : 272;
  flyoutFlipLeft.value = rect.right + 10 + width > window.innerWidth - 12 && rect.left - 10 - width >= 8;
}

function estimateFlyoutHeight(panelKind: 'usage' | 'orchestrator' | 'effort', target: Exclude<FlyoutTarget, null>): number {
  if (panelKind === 'usage') return 260;
  if (panelKind === 'orchestrator') return 320;
  const model = target.kind === 'model' ? allChoices.value.find((c) => c.value === target.value) : null;
  const count = model?.efforts.length ?? 4;
  return Math.min(360, count * 44 + 10);
}

function updateFlyoutTop(
  target: Exclude<FlyoutTarget, null>,
  panelKind: 'usage' | 'orchestrator' | 'effort',
  useMeasured: boolean,
) {
  const shell = shellEl.value;
  if (!shell) return;
  const shellRect = shell.getBoundingClientRect();
  if (shellRect.height === 0) return;
  const measuredHeight = useMeasured ? (flyoutEl.value?.offsetHeight || 0) : 0;
  const flyoutHeight = measuredHeight > 0 ? measuredHeight : estimateFlyoutHeight(panelKind, target);
  const pad = 12;

  let desiredTop: number;
  if (target.kind === 'usage') {
    desiredTop = shellRect.height - flyoutHeight;
  } else {
    const idx = filteredChoices.value.findIndex((c) => c.value === target.value);
    const list = listEl.value;
    const row = idx >= 0 ? list?.querySelector<HTMLElement>(`.model-row[data-index="${idx}"]`) : null;
    if (row && list) {
      const rowRect = row.getBoundingClientRect();
      const listRect = list.getBoundingClientRect();
      const clampedRowTop = Math.max(listRect.top, Math.min(rowRect.top, listRect.bottom - rowRect.height));
      desiredTop = clampedRowTop - shellRect.top - (panelKind === 'effort' ? 5 : 0);
    } else {
      desiredTop = 0;
    }
  }

  let absTop = shellRect.top + desiredTop;
  absTop = Math.min(absTop, window.innerHeight - pad - flyoutHeight);
  absTop = Math.max(absTop, pad);
  flyoutTop.value = Math.round(absTop - shellRect.top);
}

function onListScroll() {
  const target = flyoutTarget.value;
  const panelKind = flyoutPanelKind.value;
  if (!target || !panelKind || target.kind !== 'model' || flyoutClosing.value) return;
  updateFlyoutTop(target, panelKind, true);
}

function openFlyout(target: Exclude<FlyoutTarget, null>, focusInside = false) {
  clearTimeout(flyoutExitTimer);
  const wasOpen = flyoutTarget.value !== null && !flyoutClosing.value;
  const prevKind = flyoutPanelKind.value;
  const model = target.kind === 'model' ? allChoices.value.find((c) => c.value === target.value) : null;
  const panelKind = target.kind === 'usage' ? 'usage' : (model?.orchestrator && hasOrchestratorConfig.value ? 'orchestrator' : 'effort');
  const sameKind = wasOpen && prevKind === panelKind;
  flyoutClosing.value = false;
  flyoutSettled.value = wasOpen;
  computeFlipLeft(panelKind);
  updateFlyoutTop(target, panelKind, sameKind);
  flyoutTarget.value = target;
  void nextTick(() => {
    if (flyoutTarget.value !== target || flyoutClosing.value) return;
    updateFlyoutTop(target, panelKind, true);
    if (focusInside) {
      flyoutEl.value?.querySelector<HTMLElement>('button')?.focus();
    }
  });
}

function closeFlyout() {
  clearTimeout(flyoutExitTimer);
  if (!flyoutTarget.value) return;
  if (!isMotionEnabled()) {
    flyoutTarget.value = null;
    flyoutClosing.value = false;
    flyoutSettled.value = false;
    return;
  }
  flyoutClosing.value = true;
  flyoutExitTimer = setTimeout(() => {
    if (flyoutClosing.value) {
      flyoutTarget.value = null;
      flyoutClosing.value = false;
      flyoutSettled.value = false;
    }
  }, 110);
}

function onRowEnter(choice: EnrichedChoice, idx: number) {
  clearTimeout(closeTimer);
  clearTimeout(hoverTimer);
  highlightIndex.value = idx;
  const delay = flyoutTarget.value && !flyoutClosing.value && choice.hasSub ? 45 : 110;
  hoverTimer = setTimeout(() => {
    if (choice.hasSub) openFlyout({ kind: 'model', value: choice.value });
    else closeFlyout();
  }, delay);
}

function onUsageEnter() {
  clearTimeout(closeTimer);
  clearTimeout(hoverTimer);
  highlightIndex.value = filteredChoices.value.length;
  hoverTimer = setTimeout(() => openFlyout({ kind: 'usage' }), 110);
}

function onShellLeave() {
  clearTimeout(hoverTimer);
  closeTimer = setTimeout(() => {
    if (!flyoutEl.value?.contains(document.activeElement)) closeFlyout();
  }, 180);
}

function onShellEnter() {
  clearTimeout(closeTimer);
}

function hideDesktop() {
  clearTimeout(hoverTimer);
  clearTimeout(closeTimer);
  clearTimeout(flyoutExitTimer);
  flyoutTarget.value = null;
  flyoutClosing.value = false;
  flyoutSettled.value = false;
  popover.value?.hide();
}

function pickModel(choice: EnrichedChoice, effortValue?: string, close = true) {
  if (close) {
    if (useSheet.value) sheetOpen.value = false;
    else hideDesktop();
  }
  if (effortValue !== undefined) {
    if (choice.value === props.modelOption.current) {
      if (effortValue !== currentEffort.value) emit('pickEffort', effortValue);
    } else {
      emit('pickModelEffort', choice.value, effortValue);
    }
    return;
  }
  if (choice.value !== props.modelOption.current) {
    emit('pickModelEffort', choice.value);
  }
}

function onRowClick(choice: EnrichedChoice) {
  if (choice.orchestrator) {
    pickModel(choice);
    return;
  }
  if (choice.hasSub && choice.value === props.modelOption.current) {
    openFlyout({ kind: 'model', value: choice.value }, true);
    return;
  }
  pickModel(choice);
}

function onPopoverShow() {
  popoverOpen.value = true;
  const activeIdx = filteredChoices.value.findIndex((c) => c.value === props.modelOption.current);
  highlightIndex.value = activeIdx >= 0 ? activeIdx : 0;
  void nextTick(() => {
    updatePillPosition(highlightIndex.value);
    if (pendingInitialFlyout) {
      const target = pendingInitialFlyout;
      pendingInitialFlyout = null;
      openFlyout(target, true);
    } else if (needsSearch.value) {
      searchInputEl()?.focus();
    } else {
      listEl.value?.querySelector<HTMLElement>(`.model-row[data-index="${highlightIndex.value}"]`)?.focus();
    }
  });
}

function onPopoverHide() {
  popoverOpen.value = false;
  flyoutTarget.value = null;
  flyoutClosing.value = false;
  flyoutSettled.value = false;
  searchQuery.value = '';
  pillVisible.value = false;
}

function onShellKeydown(event: KeyboardEvent) {
  const models = filteredChoices.value;
  const total = models.length + (hasUsage.value ? 1 : 0);
  const inFlyout = Boolean(flyoutEl.value?.contains(document.activeElement));
  const inSearch = document.activeElement === searchInputEl();

  if (event.key === 'Escape') {
    if (flyoutTarget.value && !flyoutClosing.value) {
      event.preventDefault();
      event.stopPropagation();
      closeFlyout();
      void nextTick(() => {
        shellEl.value?.querySelector<HTMLElement>(`[data-nav-index="${highlightIndex.value}"]`)?.focus();
      });
    } else {
      event.preventDefault();
      hideDesktop();
      triggerEl()?.focus();
    }
    return;
  }

  if (inFlyout) {
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      closeFlyout();
      shellEl.value?.querySelector<HTMLElement>(`[data-nav-index="${highlightIndex.value}"]`)?.focus();
    }
    return;
  }

  if (event.key === 'ArrowDown' && total > 0) {
    event.preventDefault();
    highlightIndex.value = (highlightIndex.value + 1) % total;
    const row = shellEl.value?.querySelector<HTMLElement>(`[data-nav-index="${highlightIndex.value}"]`);
    row?.scrollIntoView({ block: 'nearest' });
    row?.focus();
  } else if (event.key === 'ArrowUp' && total > 0) {
    event.preventDefault();
    highlightIndex.value = (highlightIndex.value - 1 + total) % total;
    const row = shellEl.value?.querySelector<HTMLElement>(`[data-nav-index="${highlightIndex.value}"]`);
    row?.scrollIntoView({ block: 'nearest' });
    row?.focus();
  } else if (event.key === 'ArrowRight' && !inSearch) {
    if (hasUsage.value && highlightIndex.value === models.length) {
      event.preventDefault();
      openFlyout({ kind: 'usage' }, true);
    } else {
      const target = models[highlightIndex.value];
      if (target?.hasSub) {
        event.preventDefault();
        openFlyout({ kind: 'model', value: target.value }, true);
      }
    }
  } else if (event.key === 'Enter' && inSearch && models[0]) {
    event.preventDefault();
    pickModel(models[0]);
  }
}

let pendingInitialFlyout: FlyoutTarget = null;

watch(sheetOpen, (open) => {
  if (!open) {
    sheetStack.value = [{ view: 'root' }];
    sheetAnimDir.value = 'none';
    searchQuery.value = '';
  }
});

function toggle(event: Event) {
  if (useSheet.value) {
    if (event.type === 'touchend') {
      const { touches, changedTouches } = event as TouchEvent;
      const el = triggerEl();
      if (touches.length || changedTouches.length !== 1 || !el) return;
      event.preventDefault();
      const touch = changedTouches[0]!;
      const rect = el.getBoundingClientRect();
      if (touch.clientX < rect.left || touch.clientX > rect.right || touch.clientY < rect.top || touch.clientY > rect.bottom) return;
      lastTouchToggleAt = Date.now();
    } else if (event.type === 'click' && Date.now() - lastTouchToggleAt < 450) {
      return;
    }
    sheetStack.value = [{ view: 'root' }];
    sheetAnimDir.value = 'none';
    sheetOpen.value = true;
    return;
  }
  popover.value?.toggle(event);
}

function open() {
  if (useSheet.value) {
    sheetStack.value = [{ view: 'root' }];
    sheetAnimDir.value = 'none';
    sheetOpen.value = true;
  } else if (triggerEl()) {
    popover.value?.show(new Event('click'), triggerEl()!);
  }
}

function openEffort() {
  const active = selectedChoice.value;
  if (!active?.hasSub) {
    open();
    return;
  }
  if (useSheet.value) {
    sheetStack.value = [{ view: 'root' }, { view: 'effort', value: active.value }];
    sheetAnimDir.value = 'none';
    sheetOpen.value = true;
  } else if (triggerEl()) {
    pendingInitialFlyout = { kind: 'model', value: active.value };
    popover.value?.show(new Event('click'), triggerEl()!);
  }
}

function openUsage(): boolean {
  if (!hasUsage.value) return false;
  if (useSheet.value) {
    sheetStack.value = [{ view: 'root' }, { view: 'usage' }];
    sheetAnimDir.value = 'none';
    sheetOpen.value = true;
  } else if (triggerEl()) {
    pendingInitialFlyout = { kind: 'usage' };
    popover.value?.show(new Event('click'), triggerEl()!);
  }
  return true;
}

defineExpose({ open, openEffort, openUsage });

const sheetTop = computed<SheetView>(() => sheetStack.value[sheetStack.value.length - 1] ?? { view: 'root' });
const sheetEffortModel = computed(() => {
  const top = sheetTop.value;
  if (top.view !== 'effort') return null;
  return allChoices.value.find((c) => c.value === top.value) ?? null;
});

const sheetOrchestratorModel = computed(() => {
  const top = sheetTop.value;
  if (top.view !== 'orchestrator') return null;
  return allChoices.value.find((c) => c.value === top.value) ?? null;
});

const sheetPlannerGroup = computed(() => matchedPlannerGroup(sheetOrchestratorModel.value));

function spawnLeavingClone(dir: 'right' | 'left') {
  const vp = sheetViewport.value;
  const current = vp?.querySelector<HTMLElement>('.sheet-view:not(.leaving)');
  if (!current || !isMotionEnabled() || !vp) return;
  const clone = current.cloneNode(true) as HTMLElement;
  clone.classList.remove('from-left', 'from-right');
  clone.classList.add('leaving', dir === 'right' ? 'to-left' : 'to-right');
  clone.setAttribute('aria-hidden', 'true');
  const remove = () => clone.remove();
  clone.addEventListener('animationend', remove, { once: true });
  setTimeout(remove, 200);
  vp.appendChild(clone);
}

function pushSheet(view: SheetView) {
  spawnLeavingClone('right');
  sheetAnimDir.value = 'right';
  sheetStack.value = [...sheetStack.value, view];
}

function popSheet() {
  if (sheetStack.value.length <= 1) {
    sheetOpen.value = false;
    return;
  }
  spawnLeavingClone('left');
  sheetAnimDir.value = 'left';
  sheetStack.value = sheetStack.value.slice(0, -1);
}

function onSheetPick(choice: EnrichedChoice) {
  if (choice.value !== props.modelOption.current) {
    emit('pickModelEffort', choice.value);
  }
}

function onSheetQuickEffort(effort: string) {
  if (effort !== currentEffort.value) emit('pickEffort', effort);
}

function onSheetEffortPick(choice: EnrichedChoice, effort: string) {
  pickModel(choice, effort, false);
  popSheet();
}

function dialogElement(): HTMLElement | null {
  return sheetViewport.value?.closest<HTMLElement>('.p-dialog.model-sheet') ?? null;
}

function maskElement(): HTMLElement | null {
  return sheetViewport.value?.closest<HTMLElement>('.p-dialog-mask') ?? null;
}

function onDragStart(event: PointerEvent) {
  const target = event.target as HTMLElement | null;
  if (target?.closest('button, input, select')) return;
  const dialog = dialogElement();
  if (!dialog) return;
  dragStartY = event.clientY;
  dragPointerId = event.pointerId;
  dragDelta = 0;
  dialog.classList.add('dragging');
  maskElement()?.classList.add('dragging');
  try { (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId); } catch {}
}

function onDragMove(event: PointerEvent) {
  if (dragPointerId === null || event.pointerId !== dragPointerId || dragStartY === null) return;
  const dialog = dialogElement();
  if (!dialog) return;
  dragDelta = Math.max(0, event.clientY - dragStartY);
  dialog.style.transform = `translateY(${dragDelta}px)`;
  const mask = maskElement();
  if (mask) mask.style.opacity = String(1 - Math.min(dragDelta / 320, 0.7));
}

function onDragEnd(event: PointerEvent) {
  if (dragPointerId === null || event.pointerId !== dragPointerId) return;
  const dialog = dialogElement();
  const mask = maskElement();
  const shouldClose = dragDelta > 85;
  if (dialog) {
    dialog.classList.remove('dragging');
    dialog.style.transform = '';
  }
  if (mask) {
    mask.classList.remove('dragging');
    mask.style.opacity = '';
  }
  dragStartY = null;
  dragPointerId = null;
  dragDelta = 0;
  if (shouldClose) sheetOpen.value = false;
}
</script>

<template>
  <VButton
    :id="triggerId"
    ref="trigger"
    v-tooltip="triggerTitle"
    type="button"
    unstyled
    class="model-trigger"
    :class="{ compact: narrow || useSheet }"
    :aria-label="triggerTitle"
    :aria-expanded="useSheet ? sheetOpen : popoverOpen"
    aria-haspopup="dialog"
    data-testid="chat-model"
    @touchstart="useSheet && $event.preventDefault()"
    @touchend="useSheet && toggle($event)"
    @mousedown="useSheet && $event.preventDefault()"
    @click="toggle($event)"
  >
    <span class="trigger-icon">
      <Waypoints v-if="selectedChoice?.orchestrator" :size="useSheet ? 15 : 14" class="orch-ico" aria-hidden="true" />
      <HarnessIcon v-else :harness="selectedChoice?.vendor ?? provider ?? 'acp'" :size="useSheet ? 15 : 14" />
    </span>
    <span class="trigger-label" :class="{ 'swap-pulse': triggerPulse }">
      <span class="trigger-name">{{ triggerModelLabel }}</span>
      <template v-if="currentEffortLabel">
        <span class="trigger-sep" aria-hidden="true">·</span>
        <span class="trigger-effort">{{ currentEffortLabel }}</span>
      </template>
    </span>
    <ChevronDown :size="12" class="trigger-chev" aria-hidden="true" />
  </VButton>

  <PhoneSheet v-if="useSheet" v-model="sheetOpen" class="model-sheet" :label="t('chat.modelPicker.title')">
    <div ref="sheetViewport" class="sheet-viewport">
      <div
        v-if="sheetTop.view === 'root'"
        key="root"
        class="sheet-view"
        :class="sheetAnimDir === 'left' ? 'from-left' : sheetAnimDir === 'right' ? 'from-right' : ''"
      >
        <div class="sheet-handle-area" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <div class="sheet-handle" aria-hidden="true" />
        </div>
        <div class="sheet-head" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <span class="sheet-title">
            {{ t('chat.modelPicker.title') }}
            <span v-if="providerLabel" class="pane-badge">{{ providerLabel }}</span>
          </span>
          <VButton type="button" unstyled class="sheet-icon-btn" :aria-label="t('common.close')" @click="sheetOpen = false">
            <X :size="16" aria-hidden="true" />
          </VButton>
        </div>

        <div v-if="needsSearch" class="search-wrap phone">
          <div class="search-inner">
            <Search :size="15" class="search-ico" aria-hidden="true" />
            <VInputText
              v-model="searchQuery"
              type="search"
              unstyled
              class="search-input phone"
              :placeholder="t('chat.modelPicker.searchPlaceholder')"
              :aria-label="t('chat.modelPicker.searchPlaceholder')"
              autocomplete="off"
            />
          </div>
        </div>

        <div v-auto-animate class="sheet-scroll">
          <div v-if="!filteredChoices.length" class="list-empty">
            {{ t('chat.modelPicker.noMatches', { query: searchQuery }) }}
          </div>
          <div
            v-for="choice in filteredChoices"
            :key="choice.value"
            class="sheet-model-group"
            :data-group-id="choice.value"
          >
            <div class="sheet-model-row" :class="{ selected: choice.value === modelOption.current }">
              <VButton
                type="button"
                unstyled
                class="sheet-model-pick"
                data-testid="chat-model-choice"
                @click="onSheetPick(choice)"
              >
                <span class="row-icon">
                  <Waypoints v-if="choice.orchestrator" :size="18" class="orch-ico" aria-hidden="true" />
                  <HarnessIcon v-else :harness="choice.vendor" :size="18" />
                </span>
                <span class="sheet-model-text">
                  <span class="sheet-model-top">
                    <span class="sheet-model-name">{{ choice.label }}</span>
                    <span v-if="choice.tier" class="tier-pill" :class="`tier-${choice.tier}`">{{ t(`chat.modelTier.${choice.tier}`) }}</span>
                    <span v-else-if="choice.orchestrator" class="tier-pill tier-role">{{ t('chat.modelTier.role') }}</span>
                  </span>
                  <span v-if="choice.description" class="sheet-model-sub">{{ choice.description }}</span>
                </span>
              </VButton>
              <VButton
                v-if="choice.hasSub"
                type="button"
                unstyled
                class="sheet-drill-btn"
                :aria-label="t('chat.modelPicker.configure', { name: choice.label })"
                @click="pushSheet({ view: choice.orchestrator ? 'orchestrator' : 'effort', value: choice.value })"
              >
                <ChevronRight :size="16" aria-hidden="true" />
              </VButton>
            </div>
            <div v-if="choice.value === modelOption.current && !choice.orchestrator && choice.efforts.length > 0" class="sheet-inline-quick">
              <div class="sheet-seg" role="group" :aria-label="t('chat.modelPicker.effortTitle')">
                <VButton
                  v-for="effort in choice.efforts"
                  :key="effort"
                  type="button"
                  unstyled
                  class="sheet-seg-btn"
                  :aria-pressed="effort === currentEffort"
                  data-testid="chat-effort-choice"
                  @click="onSheetQuickEffort(effort)"
                >
                  {{ effortLabelOf(effort, true) }}
                </VButton>
              </div>
            </div>
          </div>
        </div>

        <div v-if="hasUsage" class="sheet-foot">
          <VButton type="button" unstyled class="sheet-usage-btn" data-testid="model-picker-usage" @click="pushSheet({ view: 'usage' })">
            <Activity :size="16" aria-hidden="true" />
            <span>{{ t('chat.modelPicker.viewUsage') }}</span>
            <span v-if="tightestWindow" class="mini-status tnum">
              <span :class="`tone-${toneOf(tightestWindow.pct)}`">{{ windowAmountText(tightestWindow.row) }}</span>
              <svg v-if="tightestWindow.pct !== null" class="ring-svg" width="18" height="18" viewBox="0 0 18 18" fill="none" aria-hidden="true">
                <circle cx="9" cy="9" r="7.5" stroke="var(--vr-color-border-strong)" stroke-width="2" />
                <circle
                  cx="9"
                  cy="9"
                  r="7.5"
                  class="ring-progress"
                  :class="`tone-${toneOf(tightestWindow.pct)}`"
                  :style="{ '--ring-val': String(tightestWindow.pct) }"
                  stroke="currentColor"
                  stroke-width="2"
                  stroke-linecap="round"
                  pathLength="100"
                  :stroke-dasharray="`${tightestWindow.pct} 100`"
                  transform="rotate(-90 9 9)"
                />
              </svg>
            </span>
            <ChevronRight :size="16" aria-hidden="true" />
          </VButton>
        </div>
      </div>

      <div
        v-else-if="sheetTop.view === 'orchestrator' && sheetOrchestratorModel && hasOrchestratorConfig"
        :key="`orchestrator:${sheetOrchestratorModel.value}`"
        class="sheet-view"
        :class="sheetAnimDir === 'left' ? 'from-left' : sheetAnimDir === 'right' ? 'from-right' : ''"
      >
        <div class="sheet-handle-area" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <div class="sheet-handle" aria-hidden="true" />
        </div>
        <div class="sheet-head sub" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <VButton type="button" unstyled class="sheet-icon-btn" @click="popSheet">
            <ArrowLeft :size="16" aria-hidden="true" />
            <span>{{ t('chat.modelPicker.models') }}</span>
          </VButton>
          <span class="sheet-title">
            {{ sheetOrchestratorModel.label }}
          </span>
        </div>
        <div class="sheet-scroll">
          <div v-if="sheetPlannerGroup" class="orch-section phone">
            <div class="orch-head">
              <span class="orch-label">{{ t('chat.modelPicker.planner') }}</span>
              <span class="orch-model-name">{{ sheetPlannerGroup.baseName }}</span>
            </div>
            <div class="sheet-seg" role="group" :aria-label="t('chat.modelPicker.planner')">
              <VButton
                v-for="entry in sheetPlannerGroup.efforts"
                :key="entry.rawValue"
                type="button"
                unstyled
                class="sheet-seg-btn"
                :aria-pressed="orchestratorPlannerOption?.current === entry.rawValue"
                data-testid="orchestrator-planner-effort"
                @click="pickRoleEffort(orchestratorPlannerOption, entry.rawValue, sheetOrchestratorModel)"
              >
                {{ roleEffortShort(entry) }}
              </VButton>
            </div>
          </div>
          <div v-if="executorGroups.length" class="orch-section phone">
            <div class="orch-head">
              <span class="orch-label">{{ t('chat.modelPicker.executor') }}</span>
              <span v-if="activeExecutorGroup" class="orch-model-name">{{ activeExecutorGroup.baseName }}</span>
            </div>
            <div class="orch-exec-list" role="listbox" :aria-label="t('chat.modelPicker.executor')">
              <VButton
                v-for="group in executorGroups"
                :key="group.baseName"
                type="button"
                unstyled
                class="orch-exec-row phone"
                role="option"
                :aria-selected="activeExecutorGroup?.baseName === group.baseName"
                data-testid="orchestrator-executor-model"
                @click="pickExecutorGroup(group)"
              >
                <span class="row-icon"><HarnessIcon :harness="group.vendor" :size="16" /></span>
                <span class="orch-exec-name">{{ group.baseName }}</span>
                <Check :size="15" class="effort-check" aria-hidden="true" />
              </VButton>
            </div>
            <div v-if="activeExecutorGroup" class="sheet-seg" role="group" :aria-label="t('chat.modelPicker.effortTitle')">
              <VButton
                v-for="entry in activeExecutorGroup.efforts"
                :key="entry.rawValue"
                type="button"
                unstyled
                class="sheet-seg-btn"
                :aria-pressed="orchestratorExecutorOption?.current === entry.rawValue"
                data-testid="orchestrator-executor-effort"
                @click="pickRoleEffort(orchestratorExecutorOption, entry.rawValue)"
              >
                {{ roleEffortShort(entry) }}
              </VButton>
            </div>
          </div>
          <p class="orch-note">{{ t('chat.modelPicker.orchestratorGlobalNote') }}</p>
        </div>
      </div>

      <div
        v-else-if="sheetTop.view === 'effort' && sheetEffortModel?.hasSub"
        :key="`effort:${sheetEffortModel.value}`"
        class="sheet-view"
        :class="sheetAnimDir === 'left' ? 'from-left' : sheetAnimDir === 'right' ? 'from-right' : ''"
      >
        <div class="sheet-handle-area" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <div class="sheet-handle" aria-hidden="true" />
        </div>
        <div class="sheet-head sub" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <VButton type="button" unstyled class="sheet-icon-btn" @click="popSheet">
            <ArrowLeft :size="16" aria-hidden="true" />
            <span>{{ t('chat.modelPicker.models') }}</span>
          </VButton>
          <span class="sheet-title">
            {{ sheetEffortModel.shortLabel }}
            <span v-if="sheetEffortModel.tier" class="tier-pill" :class="`tier-${sheetEffortModel.tier}`">{{ t(`chat.modelTier.${sheetEffortModel.tier}`) }}</span>
          </span>
        </div>
        <div class="sheet-scroll">
          <p v-if="sheetEffortModel.description" class="effort-note">{{ sheetEffortModel.description }}</p>
          <VButton
            v-for="effort in sheetEffortModel.efforts"
            :key="effort"
            type="button"
            unstyled
            class="effort-option phone"
            :aria-pressed="sheetEffortModel.value === modelOption.current && effort === currentEffort"
            data-testid="chat-effort-choice"
            @click="onSheetEffortPick(sheetEffortModel, effort)"
          >
            <span class="effort-opt-text">
              <span class="effort-opt-name">{{ effortLabelOf(effort, false) }}</span>
              <span v-if="effortDescOf(effort)" class="effort-opt-desc">{{ effortDescOf(effort) }}</span>
            </span>
            <Check :size="16" class="effort-check" aria-hidden="true" />
          </VButton>
        </div>
      </div>

      <div
        v-else-if="sheetTop.view === 'usage'"
        key="usage"
        class="sheet-view"
        :class="sheetAnimDir === 'left' ? 'from-left' : sheetAnimDir === 'right' ? 'from-right' : ''"
      >
        <div class="sheet-handle-area" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <div class="sheet-handle" aria-hidden="true" />
        </div>
        <div class="sheet-head sub" @pointerdown="onDragStart" @pointermove="onDragMove" @pointerup="onDragEnd" @pointercancel="onDragEnd">
          <VButton type="button" unstyled class="sheet-icon-btn" @click="popSheet">
            <ArrowLeft :size="16" aria-hidden="true" />
            <span>{{ t('chat.modelPicker.models') }}</span>
          </VButton>
          <span class="sheet-title">{{ t('chat.modelPicker.usageTitle') }}</span>
        </div>
        <div class="sheet-scroll">
          <div class="usage-body">
            <div v-for="pool in usagePools" :key="pool.id" class="usage-pool">
              <div class="usage-pool-head">
                <span class="usage-pool-title">{{ pool.label }}</span>
                <span v-if="pool.active" class="pool-chip">{{ t('chat.modelPicker.activePool') }}</span>
              </div>
              <div v-for="(row, idx) in pool.rows" :key="`${row.durationMinutes}:${row.resetsAt}:${idx}`" class="usage-window-row">
                <div class="usage-window-left">
                  <span class="usage-window-label">{{ durationLabel(row) }}</span>
                  <span v-if="row.resetsAt !== null" class="usage-window-reset">
                    {{ t('chat.subscriptionLimits.resetsAt', { time: formatDate(row.resetsAt, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) }) }}
                  </span>
                </div>
                <div class="usage-window-right tnum">
                  <span :class="`tone-${toneOf(windowPercent(row))}`">{{ windowAmountText(row) }}</span>
                  <svg v-if="windowPercent(row) !== null" class="ring-svg" width="22" height="22" viewBox="0 0 22 22" fill="none" aria-hidden="true">
                    <circle cx="11" cy="11" r="9.6" stroke="var(--vr-color-border-strong)" stroke-width="2.4" />
                    <circle
                      cx="11"
                      cy="11"
                      r="9.6"
                      class="ring-progress"
                      :class="`tone-${toneOf(windowPercent(row))}`"
                      :style="{ '--ring-val': String(windowPercent(row)) }"
                      stroke="currentColor"
                      stroke-width="2.4"
                      stroke-linecap="round"
                      pathLength="100"
                      :stroke-dasharray="`${windowPercent(row)} 100`"
                      transform="rotate(-90 11 11)"
                    />
                  </svg>
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  </PhoneSheet>

  <VPopover
    v-else
    ref="popover"
    append-to="body"
    class="model-picker-popover"
    :pt="{ content: { style: { padding: '0' } } }"
    :aria-label="t('chat.modelPicker.title')"
    @show="onPopoverShow"
    @hide="onPopoverHide"
  >
    <div
      ref="shellEl"
      class="picker-shell"
      @pointerenter="onShellEnter"
      @pointerleave="onShellLeave"
      @keydown="onShellKeydown"
    >
      <div ref="cardEl" class="popover-card">
        <div v-if="needsSearch" class="search-wrap">
          <div class="search-inner">
            <Search :size="14" class="search-ico" aria-hidden="true" />
            <VInputText
              ref="searchEl"
              v-model="searchQuery"
              type="search"
              unstyled
              class="search-input"
              :placeholder="t('chat.modelPicker.searchPlaceholder')"
              :aria-label="t('chat.modelPicker.searchPlaceholder')"
              autocomplete="off"
              @input="highlightIndex = 0; closeFlyout()"
            />
          </div>
        </div>

        <div :id="listId" ref="listEl" v-auto-animate class="model-list" role="listbox" :aria-label="t('chat.modelPicker.title')" @scroll="onListScroll">
          <div
            class="list-hover-pill"
            :class="{ visible: pillVisible && filteredChoices.length > 0 && highlightIndex < filteredChoices.length }"
            :style="{ height: `${pillHeight}px`, transform: `translate3d(0, ${pillTop}px, 0)` }"
            aria-hidden="true"
          />
          <div v-if="!filteredChoices.length" class="list-empty">
            {{ t('chat.modelPicker.noMatches', { query: searchQuery }) }}
          </div>
          <VButton
            v-for="(choice, idx) in filteredChoices"
            :key="choice.value"
            type="button"
            unstyled
            class="model-row"
            role="option"
            :data-index="idx"
            :data-nav-index="idx"
            :data-highlighted="highlightIndex === idx"
            :data-flyout-open="flyoutTarget?.kind === 'model' && flyoutTarget.value === choice.value && !flyoutClosing"
            :aria-selected="choice.value === modelOption.current"
            data-testid="chat-model-choice"
            @pointerenter="onRowEnter(choice, idx)"
            @click="onRowClick(choice)"
          >
            <span class="row-icon">
              <Waypoints v-if="choice.orchestrator" :size="15" class="orch-ico" aria-hidden="true" />
              <HarnessIcon v-else :harness="choice.vendor" :size="15" />
            </span>
            <span class="row-main">
              <span class="row-name">{{ choice.label }}</span>
              <span v-if="choice.value === modelOption.current && currentEffort" class="row-summary">{{ effortLabelOf(currentEffort, false) }}</span>
              <span
                v-if="choice.orchestrator"
                v-tooltip="t('chat.modelPicker.orchestratorHint')"
                class="info-trigger"
                aria-hidden="true"
              >
                <Info :size="13" />
              </span>
            </span>
            <span class="row-right">
              <span v-if="choice.tier" class="tier-pill" :class="`tier-${choice.tier}`">{{ t(`chat.modelTier.${choice.tier}`) }}</span>
              <span v-else-if="choice.orchestrator" class="tier-pill tier-role">{{ t('chat.modelTier.role') }}</span>
              <span class="row-check"><Check :size="14" aria-hidden="true" /></span>
              <span class="row-chev" :class="{ empty: !choice.hasSub }"><ChevronRight :size="14" aria-hidden="true" /></span>
            </span>
          </VButton>
        </div>

        <div v-if="hasUsage" class="popover-foot">
          <VButton
            type="button"
            unstyled
            class="usage-row-btn"
            :data-nav-index="filteredChoices.length"
            :data-highlighted="highlightIndex === filteredChoices.length"
            :data-flyout-open="flyoutTarget?.kind === 'usage' && !flyoutClosing"
            data-testid="model-picker-usage"
            @pointerenter="onUsageEnter"
            @click="openFlyout({ kind: 'usage' }, true)"
          >
            <Activity :size="15" aria-hidden="true" />
            <span>{{ t('chat.modelPicker.viewUsage') }}</span>
            <span v-if="tightestWindow" class="mini-status tnum">
              <span :class="`tone-${toneOf(tightestWindow.pct)}`">{{ windowAmountText(tightestWindow.row) }}</span>
              <svg v-if="tightestWindow.pct !== null" class="ring-svg" width="16" height="16" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                <circle cx="8" cy="8" r="6.5" stroke="var(--vr-color-border-strong)" stroke-width="2" />
                <circle
                  cx="8"
                  cy="8"
                  r="6.5"
                  class="ring-progress"
                  :class="`tone-${toneOf(tightestWindow.pct)}`"
                  :style="{ '--ring-val': String(tightestWindow.pct) }"
                  stroke="currentColor"
                  stroke-width="2"
                  stroke-linecap="round"
                  pathLength="100"
                  :stroke-dasharray="`${tightestWindow.pct} 100`"
                  transform="rotate(-90 8 8)"
                />
              </svg>
            </span>
            <span class="row-chev"><ChevronRight :size="14" aria-hidden="true" /></span>
          </VButton>
        </div>
      </div>

      <div
        v-if="flyoutTarget"
        class="side-flyout-anchor"
        :class="{ 'flip-left': flyoutFlipLeft, settled: flyoutSettled && !flyoutClosing }"
        :style="{ transform: `translate3d(0, ${flyoutTop}px, 0)` }"
      >
        <div
          ref="flyoutEl"
          class="side-flyout"
          :class="{
            open: !flyoutClosing,
            closing: flyoutClosing,
            settled: flyoutSettled,
            wide: flyoutPanelKind === 'usage',
            orch: flyoutPanelKind === 'orchestrator',
            'flip-left': flyoutFlipLeft,
          }"
          role="region"
          :aria-label="flyoutPanelKind === 'usage' ? t('chat.modelPicker.usageTitle') : (flyoutModel?.label ?? '')"
        >
        <div :key="flyoutPanelKind ?? 'none'" class="flyout-swap">
          <template v-if="flyoutPanelKind === 'usage'">
            <div class="flyout-head">
              <div class="flyout-title-row">
                <span class="flyout-title">{{ t('chat.modelPicker.usageTitle') }}</span>
                <span v-if="providerLabel" class="pane-badge">{{ providerLabel }}</span>
              </div>
            </div>
            <div class="usage-body">
              <div v-for="pool in usagePools" :key="pool.id" class="usage-pool">
                <div class="usage-pool-head">
                  <span class="usage-pool-title">{{ pool.label }}</span>
                  <span v-if="pool.active" class="pool-chip">{{ t('chat.modelPicker.activePool') }}</span>
                </div>
                <div v-for="(row, idx) in pool.rows" :key="`${row.durationMinutes}:${row.resetsAt}:${idx}`" class="usage-window-row">
                  <div class="usage-window-left">
                    <span class="usage-window-label">{{ durationLabel(row) }}</span>
                    <span v-if="row.resetsAt !== null" class="usage-window-reset">
                      {{ t('chat.subscriptionLimits.resetsAt', { time: formatDate(row.resetsAt, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) }) }}
                    </span>
                  </div>
                  <div class="usage-window-right tnum">
                    <span :class="`tone-${toneOf(windowPercent(row))}`">{{ windowAmountText(row) }}</span>
                    <svg v-if="windowPercent(row) !== null" class="ring-svg" width="22" height="22" viewBox="0 0 22 22" fill="none" aria-hidden="true">
                      <circle cx="11" cy="11" r="9.6" stroke="var(--vr-color-border-strong)" stroke-width="2.4" />
                      <circle
                        cx="11"
                        cy="11"
                        r="9.6"
                        class="ring-progress"
                        :class="`tone-${toneOf(windowPercent(row))}`"
                        :style="{ '--ring-val': String(windowPercent(row)) }"
                        stroke="currentColor"
                        stroke-width="2.4"
                        stroke-linecap="round"
                        pathLength="100"
                        :stroke-dasharray="`${windowPercent(row)} 100`"
                        transform="rotate(-90 11 11)"
                      />
                    </svg>
                  </div>
                </div>
              </div>
            </div>
          </template>
          <template v-else-if="flyoutPanelKind === 'orchestrator' && flyoutModel">
            <div class="orch-body" data-testid="orchestrator-panel">
              <div v-if="flyoutPlannerGroup" class="orch-section">
                <div class="orch-head">
                  <span class="orch-label">{{ t('chat.modelPicker.planner') }}</span>
                  <span class="orch-model-name">{{ flyoutPlannerGroup.baseName }}</span>
                </div>
                <div class="orch-seg" role="group" :aria-label="t('chat.modelPicker.planner')">
                  <VButton
                    v-for="entry in flyoutPlannerGroup.efforts"
                    :key="entry.rawValue"
                    type="button"
                    unstyled
                    class="orch-seg-btn"
                    :aria-pressed="orchestratorPlannerOption?.current === entry.rawValue"
                    data-testid="orchestrator-planner-effort"
                    @click="pickRoleEffort(orchestratorPlannerOption, entry.rawValue, flyoutModel)"
                  >
                    {{ roleEffortShort(entry) }}
                  </VButton>
                </div>
              </div>
              <div v-if="executorGroups.length" class="orch-section">
                <div class="orch-head">
                  <span class="orch-label">{{ t('chat.modelPicker.executor') }}</span>
                  <span v-if="activeExecutorGroup" class="orch-model-name">{{ activeExecutorGroup.baseName }}</span>
                </div>
                <div class="orch-exec-list" role="listbox" :aria-label="t('chat.modelPicker.executor')">
                  <VButton
                    v-for="group in executorGroups"
                    :key="group.baseName"
                    type="button"
                    unstyled
                    class="orch-exec-row"
                    role="option"
                    :aria-selected="activeExecutorGroup?.baseName === group.baseName"
                    data-testid="orchestrator-executor-model"
                    @click="pickExecutorGroup(group)"
                  >
                    <span class="row-icon"><HarnessIcon :harness="group.vendor" :size="14" /></span>
                    <span class="orch-exec-name">{{ group.baseName }}</span>
                    <Check :size="13" class="effort-check" aria-hidden="true" />
                  </VButton>
                </div>
                <div v-if="activeExecutorGroup" class="orch-seg" role="group" :aria-label="t('chat.modelPicker.effortTitle')">
                  <VButton
                    v-for="entry in activeExecutorGroup.efforts"
                    :key="entry.rawValue"
                    type="button"
                    unstyled
                    class="orch-seg-btn"
                    :aria-pressed="orchestratorExecutorOption?.current === entry.rawValue"
                    data-testid="orchestrator-executor-effort"
                    @click="pickRoleEffort(orchestratorExecutorOption, entry.rawValue)"
                  >
                    {{ roleEffortShort(entry) }}
                  </VButton>
                </div>
              </div>
              <p class="orch-note">{{ t('chat.modelPicker.orchestratorGlobalNote') }}</p>
            </div>
          </template>
          <template v-else-if="flyoutModel">
            <div class="flyout-body" role="listbox" :aria-label="t('chat.modelPicker.effortTitle')">
              <VButton
                v-for="effort in flyoutModel.efforts"
                :key="effort"
                type="button"
                unstyled
                class="effort-option"
                role="option"
                :aria-selected="flyoutModel.value === modelOption.current && effort === currentEffort"
                data-testid="chat-effort-choice"
                @click="pickModel(flyoutModel, effort)"
              >
                <span class="effort-opt-text">
                  <span class="effort-opt-name">{{ effortLabelOf(effort, false) }}</span>
                  <span v-if="effortDescOf(effort)" class="effort-opt-desc">{{ effortDescOf(effort) }}</span>
                </span>
                <Check :size="14" class="effort-check" aria-hidden="true" />
              </VButton>
            </div>
          </template>
        </div>
        </div>
      </div>
    </div>
  </VPopover>
</template>

<style scoped>
.model-trigger {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  height: 28px;
  max-width: 100%;
  padding: 0 9px 0 8px;
  border: 1px solid transparent;
  border-radius: var(--vr-radius-full);
  background: transparent;
  color: var(--vr-color-text);
  font: inherit;
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
  white-space: nowrap;
  min-width: 0;
  cursor: pointer;
  touch-action: manipulation;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard), border-color var(--vr-motion-fast) var(--vr-motion-ease-standard), transform var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.model-trigger.compact {
  min-height: 44px;
  padding-inline: 8px;
  font-size: var(--vr-font-size-label);
}

.model-trigger:hover {
  background: color-mix(in srgb, var(--vr-color-text) 8%, transparent);
}

.model-trigger:active {
  transform: scale(0.97);
}

.model-trigger[aria-expanded='true'] {
  background: color-mix(in srgb, var(--vr-color-text) 9%, transparent);
  border-color: var(--vr-color-border-strong);
}

.model-trigger:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: 1px;
}

.trigger-icon,
.row-icon {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: 0 0 auto;
}

.orch-ico {
  color: var(--vr-role-ico);
}

.trigger-label {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  overflow: hidden;
}

.trigger-label.swap-pulse {
  animation: swapPulse var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized) both;
}

@keyframes swapPulse {
  from { opacity: 0.35; transform: translateY(3px); }
  to { opacity: 1; transform: translateY(0); }
}

.trigger-name {
  overflow: hidden;
  text-overflow: ellipsis;
  font-weight: 600;
}

.trigger-sep {
  color: var(--vr-color-text-muted);
  flex: 0 0 auto;
}

.trigger-effort {
  color: var(--vr-color-text-muted);
  font-weight: 500;
  overflow: hidden;
  text-overflow: ellipsis;
}

.trigger-chev {
  color: var(--vr-color-text-muted);
  flex: 0 0 auto;
  transition: transform var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized);
}

.model-trigger[aria-expanded='true'] .trigger-chev {
  transform: rotate(180deg);
}

:global(.p-popover.model-picker-popover) {
  overflow: visible;
  background: transparent;
  border: 0;
  box-shadow: none;
}

:global(.p-popover.model-picker-popover::before),
:global(.p-popover.model-picker-popover::after) {
  display: none;
}

:global(.p-popover.model-picker-popover .p-popover-content) {
  overflow: visible;
  background: transparent;
  padding: 0;
}

.picker-shell {
  position: relative;
  display: inline-block;
}

.popover-card {
  width: max-content;
  min-width: 344px;
  max-width: min(410px, calc(100vw - 24px));
  border-radius: 14px;
  background: var(--vr-color-surface-raised);
  box-shadow: var(--vr-shadow-popover), 0 0 0 1px var(--vr-color-border-strong);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.pane-badge {
  display: inline-flex;
  align-items: center;
  height: 20px;
  padding: 0 7px;
  border-radius: var(--vr-radius-full);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-2xs);
  font-weight: 500;
  white-space: nowrap;
}

.search-wrap {
  padding: 8px 10px 4px;
}

.search-wrap.phone {
  padding: 8px 12px 2px;
}

.search-inner {
  position: relative;
}

.search-ico {
  position: absolute;
  left: 10px;
  top: 50%;
  transform: translateY(-50%);
  color: var(--vr-color-text-subtle);
  pointer-events: none;
}

.search-input {
  width: 100%;
  height: 32px;
  padding: 0 10px 0 32px;
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-control);
  background: var(--vr-color-surface);
  color: var(--vr-color-text);
  font: inherit;
  font-size: var(--vr-font-size-control);
}

.search-input.phone {
  height: 44px;
  font-size: var(--vr-font-size-title);
  border-radius: 12px;
}

.search-input:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: 0;
}

.model-list {
  position: relative;
  padding: 6px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  max-height: 360px;
  overflow-y: auto;
}

.list-hover-pill {
  position: absolute;
  top: 0;
  left: 6px;
  right: 6px;
  border-radius: 9px;
  background: color-mix(in srgb, var(--vr-color-text) 6%, transparent);
  pointer-events: none;
  z-index: 0;
  opacity: 0;
  transition: transform var(--vr-motion-base) var(--vr-motion-ease-standard), opacity var(--vr-motion-fast) linear;
}

.list-hover-pill.visible {
  opacity: 1;
}

.list-empty {
  padding: 20px 12px;
  text-align: center;
  font-size: var(--vr-font-size-control);
  color: var(--vr-color-text-muted);
}

.model-row {
  position: relative;
  z-index: 1;
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 34px;
  padding: 5px 9px;
  border: 0;
  border-radius: 9px;
  background: transparent;
  color: var(--vr-color-text);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard), color var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.model-row[aria-selected='true'] {
  background: color-mix(in srgb, var(--vr-color-accent) 14%, transparent);
}

.model-row[aria-selected='true'] .row-name {
  color: var(--vr-color-link);
}

.model-row[data-flyout-open='true'] {
  box-shadow: inset 0 0 0 1px var(--vr-color-border-strong);
}

.model-row:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: -2px;
}

.row-main {
  display: flex;
  align-items: center;
  flex-wrap: nowrap;
  gap: 6px;
  flex: 1 1 auto;
  min-width: 0;
}

.row-name {
  font-size: var(--vr-font-size-control);
  font-weight: 600;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.row-summary {
  font-size: var(--vr-font-size-note);
  font-weight: 500;
  color: var(--vr-color-text-muted);
  white-space: nowrap;
}

.row-right {
  display: flex;
  align-items: center;
  gap: 6px;
  flex: 0 0 auto;
  margin-left: auto;
}

.tier-pill {
  display: inline-flex;
  align-items: center;
  height: 18px;
  padding: 0 6px;
  border-radius: 5px;
  font-size: var(--vr-font-size-key);
  font-weight: 600;
  white-space: nowrap;
  flex: 0 0 auto;
}

.tier-max {
  background: color-mix(in srgb, var(--vr-status-feedback) 16%, transparent);
  color: var(--vr-color-text);
}

.tier-pro {
  background: color-mix(in srgb, var(--vr-color-accent) 12%, transparent);
  color: var(--vr-color-text);
}

.tier-balanced {
  background: color-mix(in srgb, var(--vr-color-text) 10%, transparent);
  color: var(--vr-color-text);
}

.tier-fast {
  background: color-mix(in srgb, var(--vr-color-success) 16%, transparent);
  color: var(--vr-color-text);
}

.tier-role {
  background: var(--vr-role-bg);
  color: var(--vr-role-fg);
}

.info-trigger {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  flex: 0 0 auto;
  color: var(--vr-color-text-subtle);
}

.row-check {
  width: 14px;
  height: 14px;
  color: var(--vr-color-link);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  opacity: 0;
  transform: scale(0.75);
  transition: opacity var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized), transform var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized);
}

.model-row[aria-selected='true'] .row-check {
  opacity: 1;
  transform: scale(1);
}

.row-chev {
  width: 14px;
  height: 14px;
  color: var(--vr-color-text-subtle);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  transition: transform var(--vr-motion-fast) var(--vr-motion-ease-standard), color var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.model-row:hover .row-chev,
.model-row[data-flyout-open='true'] .row-chev,
.usage-row-btn:hover .row-chev,
.usage-row-btn[data-flyout-open='true'] .row-chev {
  transform: translateX(2px);
  color: var(--vr-color-text-muted);
}

.row-chev.empty {
  visibility: hidden;
}

.popover-foot {
  border-top: 1px solid var(--vr-color-border);
  padding: 6px;
}

.usage-row-btn {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 34px;
  padding: 5px 9px;
  border: 0;
  border-radius: 9px;
  background: transparent;
  color: var(--vr-color-text);
  font: inherit;
  font-size: var(--vr-font-size-control);
  font-weight: 500;
  cursor: pointer;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.usage-row-btn:hover,
.usage-row-btn[data-highlighted='true'],
.usage-row-btn[data-flyout-open='true'] {
  background: color-mix(in srgb, var(--vr-color-text) 6%, transparent);
}

.mini-status {
  margin-left: auto;
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: var(--vr-font-size-note);
  font-weight: 600;
}

.tnum {
  font-variant-numeric: tabular-nums;
}

.tone-success { color: var(--vr-color-success); }
.tone-warn { color: var(--vr-status-feedback); }
.tone-danger { color: var(--vr-color-danger); }
.tone-info { color: var(--vr-color-link); }

.ring-svg {
  display: block;
  flex: 0 0 auto;
}

.ring-progress {
  animation: ringDraw var(--vr-motion-slow) var(--vr-motion-ease-emphasized) both;
}

@keyframes ringDraw {
  from { stroke-dasharray: 0 100; }
  to { stroke-dasharray: var(--ring-val, 0) 100; }
}

.side-flyout-anchor {
  position: absolute;
  top: 0;
  left: calc(100% + 10px);
  z-index: 5;
}

.side-flyout-anchor.flip-left {
  left: auto;
  right: calc(100% + 10px);
}

.side-flyout-anchor.settled {
  transition: transform var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.side-flyout {
  position: relative;
  width: max-content;
  min-width: 216px;
  max-width: min(320px, calc(100vw - 24px));
  border-radius: 14px;
  background: var(--vr-color-surface-raised);
  box-shadow: var(--vr-shadow-popover), 0 0 0 1px var(--vr-color-border-strong);
  transform-origin: left top;
}

.side-flyout::before {
  content: '';
  position: absolute;
  top: -12px;
  bottom: -12px;
  left: -14px;
  width: 16px;
  background: transparent;
}

.side-flyout.flip-left {
  transform-origin: right top;
}

.side-flyout.flip-left::before {
  left: auto;
  right: -14px;
}

.side-flyout.wide {
  width: 316px;
}

.side-flyout.orch {
  width: 304px;
}

.side-flyout.open {
  animation: flyInRight var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized) both;
}

.side-flyout.open.flip-left {
  animation: flyInLeft var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized) both;
}

.side-flyout.open.settled {
  animation: none;
}

.side-flyout.closing {
  pointer-events: none;
  animation: flyOutRight var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate) both;
}

.side-flyout.closing.flip-left {
  animation: flyOutLeft var(--vr-motion-overlay-out) var(--vr-motion-ease-accelerate) both;
}

.flyout-swap {
  animation: flySwap var(--vr-motion-fast) var(--vr-motion-ease-standard) both;
}

@keyframes flyInRight {
  from { opacity: 0; transform: translateX(-8px) scale(0.98); }
  to { opacity: 1; transform: translateX(0) scale(1); }
}

@keyframes flyInLeft {
  from { opacity: 0; transform: translateX(8px) scale(0.98); }
  to { opacity: 1; transform: translateX(0) scale(1); }
}

@keyframes flyOutRight {
  from { opacity: 1; transform: translateX(0) scale(1); }
  to { opacity: 0; transform: translateX(-6px) scale(0.98); }
}

@keyframes flyOutLeft {
  from { opacity: 1; transform: translateX(0) scale(1); }
  to { opacity: 0; transform: translateX(6px) scale(0.98); }
}

@keyframes flySwap {
  from { opacity: 0.65; transform: translateY(3px); }
  to { opacity: 1; transform: translateY(0); }
}

.orch-body {
  padding: 10px 11px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.orch-section {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.orch-section + .orch-section {
  padding-top: 9px;
  border-top: 1px solid var(--vr-color-border);
}

.orch-section.phone {
  padding: 10px 12px;
  border-radius: 14px;
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
}

.orch-section.phone + .orch-section.phone {
  padding-top: 10px;
  border-top: 1px solid var(--vr-color-border);
}

.orch-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.orch-label {
  font-size: var(--vr-font-size-2xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.orch-model-name {
  font-size: var(--vr-font-size-control);
  font-weight: 600;
  color: var(--vr-color-text);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.orch-exec-list {
  display: flex;
  flex-direction: column;
  gap: 1px;
  max-height: 176px;
  overflow-y: auto;
}

.orch-exec-row {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  min-height: 30px;
  padding: 4px 8px;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: var(--vr-color-text);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.orch-exec-row.phone {
  min-height: 48px;
  padding: 8px 10px;
  border-radius: 11px;
}

.orch-exec-row:hover {
  background: color-mix(in srgb, var(--vr-color-text) 6%, transparent);
}

.orch-exec-row[aria-selected='true'] {
  background: color-mix(in srgb, var(--vr-color-accent) 14%, transparent);
  color: var(--vr-color-link);
}

.orch-exec-row[aria-selected='true'] .effort-check {
  opacity: 1;
  transform: scale(1);
}

.orch-exec-name {
  flex: 1 1 auto;
  min-width: 0;
  font-size: var(--vr-font-size-control);
  font-weight: 500;
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.orch-seg {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.orch-seg-btn {
  flex: 1 1 auto;
  min-width: 44px;
  min-height: 28px;
  padding: 0 7px;
  border: 1px solid var(--vr-color-border);
  border-radius: 7px;
  background: var(--vr-color-surface);
  color: var(--vr-color-text-muted);
  font: inherit;
  font-size: var(--vr-font-size-key);
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard), color var(--vr-motion-fast) var(--vr-motion-ease-standard), border-color var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.orch-seg-btn:hover {
  color: var(--vr-color-text);
  background: color-mix(in srgb, var(--vr-color-text) 6%, transparent);
}

.orch-seg-btn[aria-pressed='true'] {
  border-color: var(--vr-color-focus);
  background: color-mix(in srgb, var(--vr-color-accent) 14%, transparent);
  color: var(--vr-color-link);
}

.orch-note {
  margin: 0;
  padding-top: 2px;
  font-size: var(--vr-font-size-2xs);
  line-height: 1.3;
  color: var(--vr-color-text-subtle);
}

.flyout-head {
  padding: 9px 12px 7px;
  border-bottom: 1px solid var(--vr-color-border);
}

.flyout-title-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.flyout-title {
  font-size: var(--vr-font-size-control);
  font-weight: 600;
}

.flyout-body {
  padding: 5px;
  display: flex;
  flex-direction: column;
  gap: 1px;
  max-height: 360px;
  overflow-y: auto;
}

.effort-option {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  padding: 5px 9px;
  border: 0;
  border-radius: 8px;
  background: transparent;
  color: var(--vr-color-text);
  font: inherit;
  text-align: left;
  cursor: pointer;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.effort-option.phone {
  min-height: 52px;
  padding: 10px 12px;
  border-radius: 12px;
}

.effort-option:hover {
  background: color-mix(in srgb, var(--vr-color-text) 6%, transparent);
}

.effort-option:is([aria-selected='true'], [aria-pressed='true']) {
  background: color-mix(in srgb, var(--vr-color-accent) 14%, transparent);
}

.effort-option:is([aria-selected='true'], [aria-pressed='true']) .effort-opt-name {
  color: var(--vr-color-link);
}

.effort-opt-text {
  display: flex;
  flex-direction: column;
  gap: 1px;
  flex: 1 1 auto;
  min-width: 0;
}

.effort-opt-name {
  font-size: var(--vr-font-size-control);
  font-weight: 600;
  line-height: 1.25;
}

.effort-opt-desc {
  font-size: var(--vr-font-size-2xs);
  line-height: 1.25;
  color: var(--vr-color-text-muted);
}

.effort-check {
  color: var(--vr-color-link);
  opacity: 0;
  transform: scale(0.75);
  flex: 0 0 auto;
  transition: opacity var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized), transform var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized);
}

.effort-option:is([aria-selected='true'], [aria-pressed='true']) .effort-check {
  opacity: 1;
  transform: scale(1);
}

.usage-body {
  padding: 10px 14px 12px;
  display: flex;
  flex-direction: column;
  gap: 12px;
}

.usage-pool + .usage-pool {
  padding-top: 12px;
  border-top: 1px solid var(--vr-color-border);
}

.usage-pool-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: 4px 6px;
  margin-bottom: 6px;
}

.usage-pool-title {
  font-size: var(--vr-font-size-note);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.pool-chip {
  display: inline-flex;
  align-items: center;
  height: 18px;
  padding: 0 6px;
  border-radius: var(--vr-radius-full);
  font-size: var(--vr-font-size-key);
  font-weight: 600;
  background: color-mix(in srgb, var(--vr-color-accent) 16%, transparent);
  color: var(--vr-color-link);
}

.usage-window-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
  padding: 5px 0;
}

.usage-window-left {
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 1px;
}

.usage-window-label {
  font-size: var(--vr-font-size-control);
  font-weight: 600;
}

.usage-window-reset {
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-subtle);
}

.usage-window-right {
  display: flex;
  align-items: center;
  gap: 8px;
  flex: 0 0 auto;
  font-size: var(--vr-font-size-control);
  font-weight: 600;
  white-space: nowrap;
}

:global(.p-dialog-mask .p-dialog.p-component.model-sheet) {
  padding-top: 0;
  background: var(--vr-color-surface-raised);
  transition: transform var(--vr-motion-overlay-in) var(--vr-motion-ease-emphasized);
}

:global(.p-dialog-mask.dragging),
:global(.p-dialog-mask .p-dialog.p-component.model-sheet.dragging) {
  transition: none !important;
}

:global(.model-sheet .p-dialog-content) {
  padding: 0;
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.sheet-viewport {
  position: relative;
  display: flex;
  flex-direction: column;
  min-height: 0;
  max-height: calc(var(--vr-app-height, 100dvh) - var(--vr-size-touch));
  overflow: hidden;
}

.sheet-view {
  display: flex;
  flex-direction: column;
  min-height: 0;
  flex: 1 1 auto;
  background: var(--vr-color-surface-raised);
}

.sheet-view.from-right {
  animation: sheetInRight var(--vr-motion-base) var(--vr-motion-ease-emphasized) both;
}

.sheet-view.from-left {
  animation: sheetInLeft var(--vr-motion-base) var(--vr-motion-ease-emphasized) both;
}

.sheet-view.leaving {
  position: absolute;
  inset: 0;
  z-index: 2;
  pointer-events: none;
}

.sheet-view.leaving.to-left {
  animation: sheetOutLeft var(--vr-motion-fast) var(--vr-motion-ease-accelerate) both;
}

.sheet-view.leaving.to-right {
  animation: sheetOutRight var(--vr-motion-fast) var(--vr-motion-ease-accelerate) both;
}

@keyframes sheetInRight {
  from { opacity: 0.9; transform: translateX(28px); }
  to { opacity: 1; transform: translateX(0); }
}

@keyframes sheetInLeft {
  from { opacity: 0.9; transform: translateX(-28px); }
  to { opacity: 1; transform: translateX(0); }
}

@keyframes sheetOutLeft {
  from { opacity: 1; transform: translateX(0); }
  to { opacity: 0; transform: translateX(-24px); }
}

@keyframes sheetOutRight {
  from { opacity: 1; transform: translateX(0); }
  to { opacity: 0; transform: translateX(24px); }
}

.sheet-handle-area {
  padding: 8px 0 2px;
  cursor: grab;
  touch-action: none;
  flex: 0 0 auto;
}

.sheet-handle {
  width: 38px;
  height: 4px;
  margin: 0 auto;
  border-radius: var(--vr-radius-full);
  background: var(--vr-color-border-strong);
}

.sheet-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 2px 8px 8px 16px;
  border-bottom: 1px solid var(--vr-color-border);
  touch-action: none;
  flex: 0 0 auto;
}

.sheet-head.sub {
  justify-content: flex-start;
  padding-left: 6px;
}

.sheet-title {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  font-size: var(--vr-font-size-title);
  font-weight: 600;
  min-width: 0;
}

.sheet-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: 4px;
  min-width: 44px;
  min-height: 44px;
  padding: 0 10px;
  border: 0;
  border-radius: 12px;
  background: transparent;
  color: var(--vr-color-text-muted);
  font: inherit;
  font-size: var(--vr-font-size-label);
  font-weight: 600;
  cursor: pointer;
}

.sheet-scroll {
  flex: 1 1 auto;
  overflow-y: auto;
  overscroll-behavior: contain;
  padding: 8px 10px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.sheet-model-group {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.sheet-model-row {
  display: flex;
  align-items: stretch;
  gap: 4px;
  border-radius: 14px;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.sheet-model-row.selected {
  background: color-mix(in srgb, var(--vr-color-accent) 14%, transparent);
}

.sheet-model-pick {
  flex: 1 1 auto;
  min-width: 0;
  min-height: 52px;
  padding: 8px 10px;
  border: 0;
  border-radius: 14px;
  background: transparent;
  color: var(--vr-color-text);
  font: inherit;
  display: flex;
  align-items: center;
  gap: 10px;
  text-align: left;
  cursor: pointer;
}

.sheet-model-text {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
  flex: 1 1 auto;
}

.sheet-model-top {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: 6px;
}

.sheet-model-name {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.sheet-model-row.selected .sheet-model-name,
.sheet-model-row.selected .sheet-model-sub {
  color: var(--vr-color-text);
}

.sheet-model-sub {
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.sheet-drill-btn {
  flex: 0 0 44px;
  min-height: 52px;
  border: 0;
  border-radius: 12px;
  background: transparent;
  color: var(--vr-color-text-muted);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
}

.sheet-inline-quick {
  margin: 0 4px 4px;
  padding: 8px;
  border-radius: 14px;
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
}

.sheet-seg {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
}

.sheet-seg-btn {
  flex: 1 1 calc(25% - 6px);
  min-width: 68px;
  min-height: 44px;
  padding: 0 8px;
  border: 1px solid var(--vr-color-border);
  border-radius: 10px;
  background: var(--vr-color-surface);
  color: var(--vr-color-text-muted);
  font: inherit;
  font-size: var(--vr-font-size-control);
  font-weight: 600;
  white-space: nowrap;
  cursor: pointer;
  transition: background-color var(--vr-motion-fast) var(--vr-motion-ease-standard), color var(--vr-motion-fast) var(--vr-motion-ease-standard), border-color var(--vr-motion-fast) var(--vr-motion-ease-standard), transform var(--vr-motion-fast) var(--vr-motion-ease-standard);
}

.sheet-seg-btn:active {
  transform: scale(0.97);
}

.sheet-seg-btn[aria-pressed='true'] {
  border-color: var(--vr-color-accent);
  background: var(--vr-color-accent);
  color: var(--vr-color-accent-contrast);
}

.sheet-foot {
  flex: 0 0 auto;
  padding: 8px 10px calc(14px + env(safe-area-inset-bottom, 0px));
  border-top: 1px solid var(--vr-color-border);
}

.sheet-usage-btn {
  width: 100%;
  min-height: 50px;
  padding: 0 12px;
  border: 1px solid var(--vr-color-border);
  border-radius: 14px;
  background: var(--vr-color-surface-muted);
  color: var(--vr-color-text);
  font: inherit;
  display: flex;
  align-items: center;
  gap: 10px;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
  cursor: pointer;
}

.effort-note {
  margin: 0 2px 4px;
  padding: 8px 10px;
  border-radius: 9px;
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}

@media (prefers-reduced-motion: reduce) {
  .side-flyout-anchor.settled {
    transition: none !important;
  }

  .ring-progress,
  .trigger-label.swap-pulse,
  .side-flyout,
  .flyout-swap,
  .sheet-view {
    animation: none !important;
  }
}

:global(:root.vr-reduce-motion) .side-flyout-anchor.settled {
  transition: none !important;
}

:global(:root.vr-reduce-motion) .ring-progress,
:global(:root.vr-reduce-motion) .trigger-label.swap-pulse,
:global(:root.vr-reduce-motion) .side-flyout,
:global(:root.vr-reduce-motion) .flyout-swap,
:global(:root.vr-reduce-motion) .sheet-view {
  animation: none !important;
}
</style>
