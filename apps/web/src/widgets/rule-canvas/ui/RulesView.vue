<script setup lang="ts">
import { computed, defineAsyncComponent, onScopeDispose, shallowRef, useTemplateRef, watch } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import {
  armSize,
  canDelete,
  canMove,
  deleteStep,
  discardDraft,
  DRAFT_STATUS,
  editRule,
  groupRules,
  insertStep,
  isBehind,
  lineDiff,
  liveRun,
  moveState,
  moveStep,
  orgNames,
  paintOf,
  runTone,
  settlePublishedDraft,
  shortVersion,
  snapshotDraft,
  startRule,
  stepAt,
  stepOf,
  stoppedAt,
  TRIGGER_PATH,
  useRuleDrafts,
  withNewRules,
  withProposal,
  type InsertAt,
  type OrgProposal,
  type RuleHub,
  type RuleAst,
  type RuleRun,
  type ShownRule,
  type StepKind,
  type StepState,
} from '../../../entities/rule';
import { describeError, useHubAdmin, useMay } from '../../../entities/session';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import ConfirmPopover from '../../../shared/ui/ConfirmPopover.vue';
import { Minus, Network, Plus, RefreshCw, Scan } from '../../../shared/ui/icons';
import type { MintedHook } from '../model/edit';
import { useIsPhone, VButton, VDialog, VMessage, VSelectButton, VTag, VToggleSwitch, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { LEGEND, RUN_COLOR, runStatusKey, STATE_COLOR, STATE_ICON } from '../lib/look';
import { problemCounts } from '../lib/problems';
import { useRuleCanvas } from '../model/canvas';
import { answerApproval, deleteRule, publishDraft, setRuleStatus, useDraftChecks } from '../model/edit';
import { useOrgProposals } from '../model/proposals';
import DraftBar, { type DraftBarView } from './DraftBar.vue';
import HookDialog from './HookDialog.vue';
import NewRuleDialog from './NewRuleDialog.vue';
import ProposalPanel from './ProposalPanel.vue';
import RuleDetail from './RuleDetail.vue';
import RuleInspector, { type InspectorTab } from './RuleInspector.vue';
import RuleList from './RuleList.vue';

const RuleCanvas = defineAsyncComponent(() => import('./RuleCanvas.vue'));

const DRAWER_BELOW_PX = 1100;

type Outcome = { kind: 'published'; version: string } | { kind: 'refused'; message: string };

const props = defineProps<{ panel?: DockviewPanelApi }>();
const { t, formatTime } = useI18n();
const phone = useIsPhone();
const { canvases, failure, loading, updatedAt, behind, scope: canvasScope, refresh } = useRuleCanvas(props.panel);
const { me, admin } = useHubAdmin();
const drafts = useRuleDrafts();
const proposals = useOrgProposals(canvases, refresh);
const mayManage = useMay('workspaces.manage');
const checks = useDraftChecks(drafts);

const scope = shallowRef<'near' | 'all'>('near');
const selected = shallowRef<string | null>(null);
const node = shallowRef<string | null>(null);
const tab = shallowRef<InspectorTab>('runs');
const run = shallowRef<string | null>(null);
const follow = shallowRef(true);
const outcomes = shallowRef<ReadonlyMap<string, Outcome>>(new Map());
const publishing = shallowRef<string | null>(null);
const theirsOpen = shallowRef<string | null>(null);
const canvas = useTemplateRef<{ zoom: number; zoomIn: () => void; zoomOut: () => void; fit: () => void }>('canvas');
const inspector = useTemplateRef<InstanceType<typeof RuleInspector>>('inspector');
const confirmDelete = useTemplateRef<InstanceType<typeof ConfirmPopover>>('confirmDelete');
const desk = useTemplateRef<HTMLElement>('desk');
const deskWidth = shallowRef(Number.POSITIVE_INFINITY);
const pendingDelete = shallowRef<{ key: string; path: string; count: number } | null>(null);
const confirmRuleDelete = useTemplateRef<InstanceType<typeof ConfirmPopover>>('confirmRuleDelete');
const deleting = shallowRef<ShownRule | null>(null);
const acting = shallowRef<string | null>(null);
const actionError = shallowRef<string | null>(null);
const creating = shallowRef(false);
const minted = shallowRef<{ name: string; hook: MintedHook } | null>(null);
const mintedOpen = computed({
  get: () => minted.value !== null,
  set: (open: boolean) => {
    if (!open) minted.value = null;
  },
});

const resize = new ResizeObserver((entries) => {
  for (const entry of entries) deskWidth.value = entry.contentRect.width;
});
watch(desk, (element, old) => {
  if (old) resize.unobserve(old);
  if (element) resize.observe(element);
});
onScopeDispose(() => resize.disconnect());
const drawer = computed(() => deskWidth.value < DRAWER_BELOW_PX);

const scopeOptions = computed(() => [
  { value: 'near', label: t('rules.filter.near'), title: t('rules.filter.nearTitle'), testId: 'rules-filter-near' },
  { value: 'all', label: t('rules.filter.all'), title: t('rules.filter.allTitle'), testId: 'rules-filter-all' },
]);

const withDrafts = computed(() => (canvases.value && !phone.value ? withNewRules(canvases.value, drafts.value, me.value?.id ?? null) : canvases.value));
const teamOrg = computed(() => canvases.value?.team?.canvas?.org ?? { workspaces: [], projects: [], links: [] });
const published = computed(() => {
  const grouped = withDrafts.value ? groupRules(withDrafts.value, scope.value === 'all') : { groups: [], links: [] };
  const overlay = phone.value ? null : proposals.overlay.value;
  return overlay ? withProposal(grouped, teamOrg.value, overlay) : grouped;
});
const proposalNames = computed(() => orgNames(teamOrg.value, proposals.proposal.value?.changes ?? []));
const proposalOpen = computed({
  get: () => proposals.open.value && proposals.proposal.value !== null,
  set: (open: boolean) => {
    if (!open) proposals.close();
  },
});
const proposalProps = computed(() => ({
  proposal: proposals.proposal.value as OrgProposal,
  proposals: proposals.proposals.value,
  names: proposalNames.value,
  ticked: proposals.ticked.value,
  author: memberName,
  refusal: mayManage.value.ok ? null : mayManage.value.reason,
  busy: proposals.busy.value,
  failure: proposals.failure.value,
  applied: proposals.applied.value,
}));
const shown = computed(() => ({
  links: published.value.links,
  groups: published.value.groups.map((group) => ({
    ...group,
    rules: group.rules.map((each) => {
      const draft = drafts.value.get(each.key);
      return draft ? { ...each, ast: draft.ast } : each;
    }),
  })),
}));
const allRules = computed(() => (canvases.value ? groupRules(canvases.value, true).groups.flatMap((group) => group.rules) : []));
const publishedRule = computed<ShownRule | null>(() => published.value.groups.flatMap((group) => group.rules).find((each) => each.key === selected.value) ?? null);
const rule = computed<ShownRule | null>(() => shown.value.groups.flatMap((group) => group.rules).find((each) => each.key === selected.value) ?? null);
const draft = computed(() => (selected.value ? (drafts.value.get(selected.value) ?? null) : null));
const check = computed(() => (selected.value ? (checks.value.get(selected.value) ?? null) : null));

const isMine = (value: ShownRule) => value.hub === 'personal' || (me.value !== null && value.owner === me.value.id);
const mayTeam = computed(() => me.value?.permissions.includes('rules.team') ?? false);
const isPublished = (value: ShownRule) => value.status !== DRAFT_STATUS;
const mayToggle = (value: ShownRule) => isPublished(value) && (isMine(value) || (value.scope.startsWith('workspace:') && mayTeam.value));
const mayAnswer = (value: ShownRule) => isPublished(value) && isMine(value) && value.waiting !== null;
const teamWorkspaces = computed(() => canvases.value?.team?.canvas?.org.workspaces ?? []);
const editable = computed(() => !phone.value && publishedRule.value !== null && isMine(publishedRule.value));
const edit = computed(() => (editable.value && selected.value ? { key: selected.value, node: node.value, busy: publishing.value === selected.value } : null));
const draftKeys = computed(() => new Set(drafts.value.keys()));
const problems = computed(() => {
  const all = new Map<string, ReadonlyMap<string, number>>();
  for (const [key, each] of checks.value) if (each.result?.problems.length) all.set(key, problemCounts(each.result.problems));
  return all;
});

const pickedRun = computed(() => rule.value?.runs.find((each) => each.id === run.value) ?? null);
const paint = computed(() => (rule.value && !draft.value ? paintOf(rule.value, pickedRun.value) : null));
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
    if (drafts.value.has(each.key)) continue;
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

watch(selected, () => {
  run.value = null;
  theirsOpen.value = null;
});
watch(rule, (value) => {
  if (!value) selected.value = null;
});
watch([rule, node], ([value, path]) => {
  if (value && path && path !== TRIGGER_PATH && !stepOf(value.ast as RuleAst, path)) node.value = null;
});

function memberName(id: string): string {
  if (me.value?.id === id) return me.value.name;
  return admin.value?.members.find((member) => member.id === id)?.name ?? id.slice(0, 8);
}

function ownerOf(value: ShownRule): string {
  return isMine(value) ? t('rules.detail.you') : memberName(value.owner);
}

function toggleProposals() {
  if (!proposals.open.value) selected.value = null;
  proposals.toggle();
}

const scopeName = computed(() => {
  const value = rule.value;
  if (!value?.scope.startsWith('workspace:')) return t('rules.personal');
  const id = value.scope.slice('workspace:'.length);
  return canvases.value?.team?.canvas?.org.workspaces.find((workspace) => workspace.id === id)?.name ?? id;
});
const readOnlyNote = computed(() => {
  if (!publishedRule.value) return null;
  if (phone.value) return t('rules.edit.phoneNote');
  return isMine(publishedRule.value) ? null : t('rules.edit.notOwner', { owner: ownerOf(publishedRule.value) });
});

function select(key: string) {
  const closing = selected.value === key && !phone.value && node.value === null;
  selected.value = closing ? null : key;
  node.value = null;
  tab.value = 'runs';
}

function selectNode(key: string, path: string) {
  selected.value = key;
  node.value = path;
  tab.value = 'node';
}

function close() {
  selected.value = null;
  node.value = null;
}

function forget(key: string) {
  if (!outcomes.value.has(key)) return;
  const next = new Map(outcomes.value);
  next.delete(key);
  outcomes.value = next;
}

function remember(key: string, outcome: Outcome) {
  const next = new Map(outcomes.value);
  next.set(key, outcome);
  outcomes.value = next;
}

function ruleByKey(key: string): ShownRule | null {
  return published.value.groups.flatMap((group) => group.rules).find((each) => each.key === key) ?? null;
}

function change(key: string, apply: (ast: RuleAst) => RuleAst) {
  if (publishing.value === key) return;
  const target = ruleByKey(key);
  if (!target || !isMine(target) || phone.value) return;
  forget(key);
  editRule(target, apply);
}

function applyEdit(apply: (ast: RuleAst) => RuleAst) {
  if (selected.value) change(selected.value, apply);
}

function insert(key: string, at: InsertAt, kind: StepKind) {
  if (publishing.value === key) return;
  let path = '';
  change(key, (ast) => {
    const inserted = insertStep(ast, at, kind);
    path = inserted.path;
    return inserted.ast;
  });
  if (path) selectNode(key, path);
}

function move(key: string, path: string, delta: -1 | 1) {
  if (publishing.value === key) return;
  const current = (drafts.value.get(key)?.ast ?? ruleByKey(key)?.ast) as RuleAst | undefined;
  if (!current || !canMove(current, path, delta)) return;
  let moved = path;
  change(key, (ast) => {
    const next = moveStep(ast, path, delta);
    moved = next.path;
    return next.ast;
  });
  if (selected.value === key && node.value === path) node.value = moved;
}

function removeNow(key: string, path: string) {
  if (publishing.value === key) return;
  const current = (drafts.value.get(key)?.ast ?? ruleByKey(key)?.ast) as RuleAst | undefined;
  if (!current || !canDelete(current, path)) return;
  change(key, (ast) => deleteStep(ast, path));
  if (selected.value === key && node.value === path) {
    node.value = null;
    tab.value = 'rule';
  }
}

function remove(target: HTMLElement, key: string, path: string) {
  if (publishing.value === key) return;
  const ast = (drafts.value.get(key)?.ast ?? ruleByKey(key)?.ast) as RuleAst | undefined;
  const found = ast ? stepOf(ast, path) : null;
  if (!ast || !found?.editable || !canDelete(ast, path)) return;
  const count = found.kind === 'if' ? armSize(ast, path, 'then') + armSize(ast, path, 'else') : 0;
  if (!count) {
    removeNow(key, path);
    return;
  }
  pendingDelete.value = { key, path, count };
  confirmDelete.value?.show(target);
}

function confirmRemove() {
  const pending = pendingDelete.value;
  pendingDelete.value = null;
  confirmDelete.value?.hide();
  if (pending) removeNow(pending.key, pending.path);
}

function discard(key: string) {
  if (publishing.value === key) return;
  discardDraft(key);
  forget(key);
  theirsOpen.value = null;
}

async function publish(key: string, base: string) {
  const current = drafts.value.get(key);
  if (!current || publishing.value) return;
  const sent = snapshotDraft(current);
  if (pendingDelete.value?.key === key) {
    pendingDelete.value = null;
    confirmDelete.value?.hide();
  }
  publishing.value = key;
  try {
    const done = await publishDraft(current, base, sent.json);
    const shownKey = current.id === null && done.id ? `${current.hub}:${done.id}` : key;
    const settled = settlePublishedDraft(key, sent, done);
    if (settled) remember(shownKey, { kind: 'published', version: done.version });
    theirsOpen.value = null;
    if (done.hook) minted.value = { name: typeof current.ast.name === 'string' ? current.ast.name : current.name, hook: done.hook };
    publishing.value = null;
    await refresh();
    if (shownKey !== key) {
      selected.value = shownKey;
      if (settled) {
        node.value = null;
        tab.value = 'runs';
      }
    }
  } catch (error) {
    remember(key, { kind: 'refused', message: describeError(error) });
    publishing.value = null;
    await refresh();
  }
}

function createRule(hub: RuleHub, ast: RuleAst) {
  const key = startRule(hub, ast);
  if (hub === 'team') scope.value = 'all';
  selected.value = key;
  node.value = TRIGGER_PATH;
  tab.value = 'node';
}

async function act(key: string, work: () => Promise<void>) {
  if (acting.value || publishing.value === key) return;
  acting.value = key;
  actionError.value = null;
  try {
    await work();
  } catch (error) {
    actionError.value = describeError(error);
  } finally {
    acting.value = null;
    await refresh();
  }
}

function toggle(enabled: boolean) {
  const target = publishedRule.value;
  if (target) void act(target.key, () => setRuleStatus(target.hub, target.id, enabled));
}

function answer(allow: boolean) {
  const target = publishedRule.value;
  if (target) void act(target.key, () => answerApproval(target.hub, target.id, allow));
}

function askDeleteRule(target: HTMLElement) {
  deleting.value = publishedRule.value;
  confirmRuleDelete.value?.show(target);
}

function confirmDeleteRule() {
  const target = deleting.value;
  deleting.value = null;
  confirmRuleDelete.value?.hide();
  if (!target) return;
  void act(target.key, async () => {
    await deleteRule(target.id);
    discardDraft(target.key);
  });
}

function showRuns() {
  node.value = null;
  tab.value = 'runs';
}

function showDiff() {
  if (!node.value && tab.value === 'node') tab.value = 'rule';
  inspector.value?.showChanges();
}

const bar = computed<DraftBarView | null>(() => {
  const current = publishedRule.value;
  if (!current || phone.value) return null;
  const mine = draft.value;
  const outcome = outcomes.value.get(current.key) ?? null;
  if (!mine) return outcome?.kind === 'published' ? { mode: 'published', name: current.name, version: shortVersion(outcome.version) } : null;
  const busy = publishing.value === current.key;
  if (isBehind(mine, current)) {
    return { mode: 'conflict', name: current.name, base: shortVersion(mine.base), theirs: shortVersion(current.version), time: formatTime(current.updated_at), opened: theirsOpen.value === current.key, busy, theirChange: lineDiff(mine.baseYaml, current.yaml) };
  }
  const result = check.value?.result ?? null;
  const failed = check.value?.failure ?? null;
  const blocked = failed
    ? t('rules.edit.bar.checkFailed', { message: failed })
    : !result
      ? t('rules.edit.bar.checkFirst')
      : result.problems.length
        ? t('rules.edit.bar.fixFirst')
        : result.version === current.version
          ? t('rules.edit.bar.nothing')
          : null;
  const refused = outcome?.kind === 'refused' ? outcome.message : null;
  return {
    mode: refused ? 'refused' : 'draft',
    fresh: mine.id === null,
    name: current.name,
    base: shortVersion(mine.base),
    version: result ? shortVersion(result.version) : t('rules.edit.publish.checking'),
    scope: scopeName.value,
    problems: result?.problems.length ?? 0,
    blocked,
    message: refused,
    busy,
    changes: result ? lineDiff(mine.baseYaml, result.yaml) : [],
  };
});

const sheetOpen = computed({
  get: () => phone.value && rule.value !== null,
  set: (open: boolean) => {
    if (!open) selected.value = null;
  },
});

const stopped = computed(() => {
  const at = pickedRun.value ? stoppedAt(pickedRun.value) : null;
  return at && publishedRule.value ? (stepAt(publishedRule.value.ast, at)?.kind ?? at) : null;
});
const followedLine = computed(() => {
  const current = followed.value;
  if (!current || !publishedRule.value) return '';
  const at = stoppedAt(current);
  const step = at ? stepAt(publishedRule.value.ast, at) : null;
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
      <VSelectButton v-model="scope" class="scope" :options="scopeOptions" :label="t('rules.filter.label')" data-testid="rules-filter" />
      <VTag v-if="drafts.size && !phone" class="drafts" :value="t('rules.edit.drafts', { count: drafts.size })" severity="warn" data-testid="rules-drafts" />
      <VButton
        v-if="proposals.proposal.value"
        v-tooltip="t('rules.proposals.toggle')"
        size="small"
        :severity="proposals.open.value ? 'info' : 'secondary'"
        :label="phone ? String(proposals.proposal.value.changes.length) : t('rules.proposals.chip', { count: proposals.proposal.value.changes.length })"
        :aria-label="t('rules.proposals.toggle')"
        :aria-pressed="proposals.open.value"
        data-testid="rules-proposals"
        @click="toggleProposals"
      >
        <template #icon><Network :size="14" /></template>
      </VButton>
      <span class="spacer" />
      <span v-if="updatedAt" class="subtle info vr-truncate vr-wide-only" data-testid="rules-updated">
        <template v-if="team">{{ t('rules.teamHub', { url: team.url }) }} · </template>{{ t('rules.updated', { time: formatTime(updatedAt) }) }}
      </span>
      <span v-tooltip="t('rules.live.follow')" class="follow">
        <VToggleSwitch v-model="follow" input-id="rules-follow" :aria-label="t('rules.live.follow')" data-testid="rules-follow" />
        <label class="vr-wide-only" for="rules-follow">{{ t('rules.live.follow') }}</label>
      </span>
      <div v-if="!phone" class="zoom">
        <VIconButton :label="t('rules.zoomOut')" data-testid="rules-zoom-out" @click="canvas?.zoomOut()">
          <template #icon><Minus :size="14" /></template>
        </VIconButton>
        <span class="zoom-value" data-testid="rules-zoom">{{ canvas?.zoom ?? 100 }}%</span>
        <VIconButton :label="t('rules.zoomIn')" data-testid="rules-zoom-in" @click="canvas?.zoomIn()">
          <template #icon><Plus :size="14" /></template>
        </VIconButton>
        <VIconButton :label="t('rules.fit')" data-testid="rules-fit" @click="canvas?.fit()">
          <template #icon><Scan :size="14" /></template>
        </VIconButton>
      </div>
      <VButton severity="secondary" size="small" :label="phone ? undefined : t('rules.refresh')" :aria-label="t('rules.refresh')" :loading="loading" data-testid="rules-refresh" @click="refresh()">
        <template #icon><RefreshCw :size="14" /></template>
      </VButton>
      <VButton v-if="!phone && canvases" size="small" :label="t('rules.create.button')" data-testid="rules-new" @click="creating = true">
        <template #icon><Plus :size="14" /></template>
      </VButton>
    </div>
    <div v-if="failure || actionError || teamError !== null || (canvases && !team) || (phone && behind && canvases)" class="notices">
      <VMessage v-if="actionError" severity="error" closable data-testid="rules-action-failed" @close="actionError = null">{{ actionError }}</VMessage>
      <VMessage v-if="failure" severity="error" data-testid="rules-failed">{{ t('rules.failed', { message: failure }) }}</VMessage>
      <VMessage v-if="phone && behind && canvases" severity="warn" data-testid="rules-behind">{{ t('rules.live.behind') }}</VMessage>
      <VMessage v-if="teamError !== null" severity="warn" data-testid="rules-team-error">{{ t('rules.empty.team', { message: teamError }) }}</VMessage>
      <p v-else-if="canvases && !team" class="subtle note" data-testid="rules-no-team">{{ t('rules.empty.noTeam') }}</p>
    </div>
    <DraftBar
      v-if="bar && selected"
      :view="bar"
      @discard="discard(selected)"
      @show-diff="showDiff"
      @publish="draft && publish(selected, draft.base)"
      @toggle-theirs="theirsOpen = theirsOpen === selected ? null : selected"
      @publish-over="publishedRule && publish(selected, publishedRule.version)"
      @show-runs="showRuns"
    />
    <div v-if="canvases && !shown.groups.length" class="empty" data-testid="rules-empty">
      <p class="empty-title">{{ allRules.length ? t('rules.empty.near') : t('rules.empty.title') }}</p>
      <p v-if="!allRules.length" class="subtle">{{ t('rules.empty.lead') }}</p>
      <VButton v-if="!phone" size="small" :label="t('rules.create.button')" data-testid="rules-empty-new" @click="creating = true">
        <template #icon><Plus :size="14" /></template>
      </VButton>
      <p v-if="!allRules.length" class="subtle">{{ t('rules.empty.hint') }}</p>
    </div>
    <div v-else-if="phone" class="phone-body">
      <RuleList :groups="shown.groups" :selected="selected" :live="liveRuns" @open="select" />
      <VDialog v-model:visible="sheetOpen" modal dismissable-mask :show-header="false" :draggable="false" class="rule-sheet" data-testid="rule-sheet">
        <RuleDetail v-if="publishedRule" :rule="publishedRule" :owner="ownerOf(publishedRule)" :run="run" :followed="followed?.id ?? null" :note="readOnlyNote" steps :toggle="mayToggle(publishedRule)" :answer="mayAnswer(publishedRule)" :busy="acting === publishedRule.key" @close="selected = null" @pick="run = $event" @toggle="toggle" @answer="answer" />
      </VDialog>
      <VDialog v-model:visible="proposalOpen" modal dismissable-mask :show-header="false" :draggable="false" class="rule-sheet" data-testid="org-proposal-sheet">
        <ProposalPanel v-if="proposals.proposal.value" v-bind="proposalProps" phone @tick="proposals.tick" @pick="proposals.pick" @apply="proposals.apply" @close="proposals.close" />
      </VDialog>
    </div>
    <div v-else-if="canvases" ref="desk" class="desk" :data-drawer="drawer || undefined">
      <div class="stage">
        <RuleCanvas
          ref="canvas"
          :groups="shown.groups"
          :links="shown.links"
          :selected="selected"
          :paints="paints"
          :live="live"
          :fit-key="fitKey"
          :edit="edit"
          :drafts="draftKeys"
          :problems="problems"
          @select="select"
          @select-node="selectNode"
          @insert="insert"
          @move="move"
          @remove="remove"
        />
        <div v-if="behind" class="run-bar behind" role="status" data-testid="rules-behind">
          <RefreshCw :size="14" />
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
      <RuleInspector
        v-if="rule && publishedRule && editable"
        ref="inspector"
        v-model:tab="tab"
        class="side"
        :rule="publishedRule"
        :ast="rule.ast as RuleAst"
        :draft="draft"
        :check="check"
        :node="node"
        :owner="ownerOf(publishedRule)"
        :scope-name="scopeName"
        :event-kinds="canvases.eventKinds"
        :run="run"
        :followed="followed?.id ?? null"
        :earlier="node !== null ? moveState(rule.ast as RuleAst, node, -1) : 'edge'"
        :later="node !== null ? moveState(rule.ast as RuleAst, node, 1) : 'edge'"
        :toggle="mayToggle(publishedRule)"
        :answer="mayAnswer(publishedRule)"
        :removable="mayToggle(publishedRule)"
        :busy="acting === publishedRule.key"
        :publishing="publishing === publishedRule.key"
        :webhooks="canvases.webhooks"
        @close="close"
        @toggle="toggle"
        @answer="answer"
        @delete-rule="askDeleteRule"
        @edit="applyEdit"
        @move="(delta) => selected && node && move(selected, node, delta)"
        @remove="(target) => selected && node && remove(target, selected, node)"
        @pick="run = $event"
      />
      <ProposalPanel v-else-if="!publishedRule && proposalOpen && proposals.proposal.value" class="side" v-bind="proposalProps" @tick="proposals.tick" @pick="proposals.pick" @apply="proposals.apply" @close="proposals.close" />
      <RuleDetail v-else-if="publishedRule" class="side" :rule="publishedRule" :owner="ownerOf(publishedRule)" :run="run" :followed="followed?.id ?? null" :note="readOnlyNote" :toggle="mayToggle(publishedRule)" :answer="mayAnswer(publishedRule)" :remove="mayToggle(publishedRule)" :busy="acting === publishedRule.key" @close="close" @pick="run = $event" @toggle="toggle" @answer="answer" @remove="askDeleteRule" />
    </div>
    <ConfirmPopover ref="confirmDelete" :question="t('rules.edit.deleteIf', { count: pendingDelete?.count ?? 0 })" :confirm-label="t('rules.edit.deleteStep')" :busy="pendingDelete !== null && publishing === pendingDelete.key" testid="rule-delete-if-confirm" @confirm="confirmRemove" @cancel="pendingDelete = null" />
    <ConfirmPopover ref="confirmRuleDelete" :question="t('rules.remove.question', { name: deleting?.name ?? '' })" :confirm-label="t('rules.remove.confirm')" testid="rule-delete-confirm" @confirm="confirmDeleteRule" @cancel="deleting = null" />
    <NewRuleDialog v-model:visible="creating" :workspaces="team?.canvas ? teamWorkspaces : []" :may-team="mayTeam" @create="createRule" />
    <HookDialog v-if="minted" v-model:visible="mintedOpen" :name="minted.name" :hook="minted.hook" />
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
  position: relative;
  display: flex;
  flex: 1;
  min-height: 0;
}

.drafts {
  flex: none;
}

.desk[data-drawer] .side {
  position: absolute;
  top: 0;
  right: 0;
  bottom: 0;
  z-index: 6;
  width: 340px;
  max-width: 90%;
  box-shadow: var(--vr-shadow-dialog);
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
