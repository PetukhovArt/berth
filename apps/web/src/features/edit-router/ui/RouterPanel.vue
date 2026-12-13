<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, type Ref } from 'vue';
import { ArrowDown, ArrowUp, Bot, ChevronRight, Factory, GitBranch, ListTree, Plus, SquareTerminal, Trash2 } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VSelect, VToggleSwitch, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { describeError, LaunchChoiceSelect } from '../../../entities/session';
import ConditionRows from './ConditionRows.vue';
import { ROUTE_KINDS, isObject, type Json } from '../model/conditionRows';
import { draftJson, loadRouter, newRule, saveRouter, type RouterDraft } from '../model/routerFile';
import { newTarget, type PreReviewExecutor } from '../model/routeTargets';
import { routeRuleLabel } from '../model/builtInRules';

const draft = ref(null) as Ref<RouterDraft | null>;
const path = shallowRef('');
const saved = shallowRef('');
const error = shallowRef<string | null>(null);
const busy = shallowRef(false);
const justSaved = shallowRef(false);
const openRuleId = shallowRef('');
const activeExecutor = computed(() => draft.value?.preReviewExecutor ?? 'cli');
const preferredReviewer = computed(() => draft.value?.preReview[0]);
const backupReviewers = computed(() => draft.value?.preReview.slice(1).length ?? 0);

function chooseExecutor(executor: PreReviewExecutor) {
  if (draft.value && activeExecutor.value !== executor) draft.value.preReviewExecutor = executor;
}

function addRule() {
  if (!draft.value) return;
  const rule = newRule(draft.value.rules.map((entry) => entry.id));
  draft.value.rules.push(rule);
  openRuleId.value = rule.id;
}

const dirty = computed(() => (draft.value ? draftJson(draft.value) !== saved.value : false));
const modeOptions = computed(() => [
  { value: 'suggest', label: t('router.modeSuggest') },
  { value: 'auto', label: t('router.modeAuto') },
]);
const kindOptions = ROUTE_KINDS.map((value) => ({ value, label: value }));
type ActionKey = 'next_in_chain' | 'switch_model' | 'continue_in';
const ACTIONS: ActionKey[] = ['next_in_chain', 'switch_model', 'continue_in'];
const actionOptions = computed(() => ACTIONS.map((value) => ({ value, label: t(`router.action.${value}`) })));

async function run(work: () => Promise<{ draft: RouterDraft; path: string }>) {
  busy.value = true;
  error.value = null;
  try {
    const loaded = await work();
    draft.value = loaded.draft;
    path.value = loaded.path;
    saved.value = draftJson(loaded.draft);
    openRuleId.value = '';
    return true;
  } catch (e) {
    error.value = describeError(e);
    return false;
  } finally {
    busy.value = false;
  }
}

const reload = () => run(loadRouter);

async function save() {
  if (!draft.value || busy.value) return;
  const current = draft.value;
  if (await run(() => saveRouter(current))) {
    justSaved.value = true;
    setTimeout(() => (justSaved.value = false), 2000);
  }
}

function move<T>(items: T[], index: number, by: number) {
  const to = index + by;
  if (to < 0 || to >= items.length) return;
  const [item] = items.splice(index, 1);
  if (item !== undefined) items.splice(to, 0, item);
}

function actionKey(action: Json): ActionKey | null {
  if (!isObject(action)) return null;
  const keys = Object.keys(action);
  const key = keys[0] as ActionKey;
  return keys.length === 1 && ACTIONS.includes(key) && isObject(action[key]) ? key : null;
}

function actionBody(action: Json): Record<string, Json> {
  const key = actionKey(action);
  const body = key && isObject(action) ? action[key] : null;
  return isObject(body) ? body : {};
}

function setActionKey(then: Json[], index: number, key: ActionKey) {
  then[index] = key === 'next_in_chain' ? { next_in_chain: {} } : key === 'switch_model' ? { switch_model: { model: 'sonnet' } } : { continue_in: { kind: 'codex' } };
}

function setActionField(then: Json[], index: number, field: 'kind' | 'model', value: string) {
  const key = actionKey(then[index] ?? null);
  if (!key) return;
  const body = { ...actionBody(then[index] ?? null) };
  if (value.trim() || field === 'kind') body[field] = value.trim();
  else delete body[field];
  then[index] = { [key]: body };
}

const str = (value: Json | undefined) => (typeof value === 'string' ? value : '');
const cooldownOf = (value: string | undefined) => {
  const n = Number(value);
  return value?.trim() && Number.isInteger(n) && n >= 0 ? n : null;
};

onMounted(() => void reload());
</script>

<template>
  <section class="router" data-testid="router-panel">
    <header class="head">
      <div class="page-title">
        <h2>{{ t('router.title') }}</h2>
        <p class="muted">{{ t('router.intro') }}</p>
      </div>
      <div class="head-actions">
        <span v-if="justSaved" class="muted" data-testid="router-saved">{{ t('router.saved') }}</span>
        <VButton size="small" severity="secondary" text :label="t('router.revert')" :disabled="!dirty || busy" data-testid="router-revert" @click="reload" />
        <VButton size="small" :label="t('router.save')" :disabled="!dirty" :loading="busy" data-testid="router-save" @click="save" />
      </div>
    </header>
    <VMessage v-if="error" severity="error" size="small" data-testid="router-error">{{ error }}</VMessage>

    <template v-if="draft">
      <section class="section factory" aria-labelledby="pre-review-heading" data-testid="router-factory-pre-review">
        <div class="section-head">
          <div class="section-icon factory-icon"><Factory :size="18" aria-hidden="true" /></div>
          <div>
            <p class="eyebrow">{{ t('router.factoryRoutes') }}</p>
            <h3 id="pre-review-heading">{{ t('router.preReview') }}</h3>
            <p class="muted">{{ t('router.preReviewChoose') }}</p>
          </div>
        </div>

        <div class="executor" role="group" :aria-label="t('router.executor')">
          <VButton type="button" unstyled class="executor-choice" :aria-pressed="activeExecutor === 'cli'" data-testid="router-pre-review-cli" :disabled="busy" @click="chooseExecutor('cli')">
            <SquareTerminal :size="16" aria-hidden="true" />
            <strong>{{ t('router.cliChoice') }}</strong>
          </VButton>
          <VButton type="button" unstyled class="executor-choice" :aria-pressed="activeExecutor === 'external'" data-testid="router-pre-review-external" :disabled="busy" @click="chooseExecutor('external')">
            <Bot :size="16" aria-hidden="true" />
            <strong>{{ t('router.externalChoice') }}</strong>
          </VButton>
        </div>

        <div v-if="activeExecutor === 'external'" class="route-summary" data-testid="router-external-summary">
          <div class="summary-label">{{ t('router.externalChoice') }}</div>
          <div class="summary-content">
            <strong v-if="draft.externalReviewer.label" data-testid="router-external-identity">{{ draft.externalReviewer.label }}</strong>
            <span class="tag" :class="{ 'tag-attention': !draft.externalReviewer.keyConfigured }" data-testid="router-external-status">
              {{ t(draft.externalReviewer.keyConfigured ? 'router.externalKeyConfigured' : 'router.externalKeyMissing') }}
            </span>
            <p>{{ t('router.externalReportHint') }}</p>
          </div>
        </div>

        <template v-else>
          <div class="route-summary" data-testid="router-cli-summary">
            <div class="summary-label">{{ t('router.cliPrimary') }}</div>
            <div v-if="preferredReviewer" class="summary-content">
              <strong>{{ preferredReviewer.kind }}</strong>
              <span class="tag">{{ t('router.cliModel') }}: {{ preferredReviewer.model || t('router.providerDefault') }}</span>
              <span class="tag">{{ t('router.cliEffort') }}: {{ preferredReviewer.effort || t('router.providerDefault') }}</span>
              <span class="tag">{{ t('router.cliBackups', { count: backupReviewers }) }}</span>
            </div>
            <p v-else class="summary-content">{{ t('router.preReviewDefault') }}</p>
          </div>
          <p class="muted">{{ t('router.preReviewHint') }}</p>
          <ol v-if="draft.preReview.length" class="chain">
            <li v-for="(entry, index) in draft.preReview" :key="index" class="chain-row" :data-testid="`router-pre-review-${index}`">
              <span class="muted">{{ index + 1 }}</span>
              <VSelect :model-value="entry.kind" :options="kindOptions" option-label="label" option-value="value" :aria-label="t('router.preReview')" data-testid="router-pre-review-kind" @update:model-value="draft.preReview[index] = newTarget($event)" />
              <LaunchChoiceSelect :model-value="entry.model" :harness="entry.kind" field="model" data-testid="router-pre-review-model" @update:model-value="entry.model = $event ?? ''" />
              <LaunchChoiceSelect :model-value="entry.effort" :harness="entry.kind" field="effort" data-testid="router-pre-review-effort" @update:model-value="entry.effort = $event ?? ''" />
              <VButton v-tooltip="t('router.moveUp')" size="small" text severity="secondary" :aria-label="t('router.moveUp')" :disabled="index === 0" @click="move(draft.preReview, index, -1)">
                <template #icon><ArrowUp :size="14" /></template>
              </VButton>
              <VButton v-tooltip="t('router.moveDown')" size="small" text severity="secondary" :aria-label="t('router.moveDown')" :disabled="index === draft.preReview.length - 1" @click="move(draft.preReview, index, 1)">
                <template #icon><ArrowDown :size="14" /></template>
              </VButton>
              <VButton v-tooltip="t('router.remove')" size="small" text severity="secondary" :aria-label="t('router.remove')" @click="draft.preReview.splice(index, 1)">
                <template #icon><Trash2 :size="14" /></template>
              </VButton>
            </li>
          </ol>
          <VButton size="small" severity="secondary" outlined class="add" :label="t('router.preReviewAdd')" data-testid="router-pre-review-add" @click="draft.preReview.push(newTarget())">
            <template #icon><Plus :size="14" /></template>
          </VButton>
        </template>
      </section>

      <section class="section" aria-labelledby="fallback-heading" data-testid="router-chain">
        <div class="section-head">
          <div class="section-icon"><GitBranch :size="17" aria-hidden="true" /></div>
          <div>
            <h3 id="fallback-heading">{{ t('router.chain') }}</h3>
            <p class="muted">{{ t('router.chainHint') }}</p>
          </div>
        </div>
        <label class="field mode-field">
          <span>{{ t('router.mode') }}</span>
          <VSelect v-model="draft.mode" :options="modeOptions" option-label="label" option-value="value" data-testid="router-mode" />
        </label>
        <p v-if="!draft.fallback.length" class="empty" data-testid="router-chain-empty">{{ t('router.chainEmpty') }}</p>
        <ol v-else class="chain">
          <li v-for="(entry, index) in draft.fallback" :key="index" class="chain-row" :data-testid="`router-chain-${index}`">
            <span class="muted">{{ index + 1 }}</span>
            <VSelect :model-value="entry.kind" :options="kindOptions" option-label="label" option-value="value" :aria-label="t('router.chain')" data-testid="router-chain-kind" @update:model-value="draft.fallback[index] = newTarget($event)" />
            <LaunchChoiceSelect :model-value="entry.model" :harness="entry.kind" field="model" data-testid="router-chain-model" @update:model-value="entry.model = $event ?? ''" />
            <LaunchChoiceSelect :model-value="entry.effort" :harness="entry.kind" field="effort" data-testid="router-chain-effort" @update:model-value="entry.effort = $event ?? ''" />
            <VButton v-tooltip="t('router.moveUp')" size="small" text severity="secondary" :aria-label="t('router.moveUp')" :disabled="index === 0" @click="move(draft.fallback, index, -1)">
              <template #icon><ArrowUp :size="14" /></template>
            </VButton>
            <VButton v-tooltip="t('router.moveDown')" size="small" text severity="secondary" :aria-label="t('router.moveDown')" :disabled="index === draft.fallback.length - 1" @click="move(draft.fallback, index, 1)">
              <template #icon><ArrowDown :size="14" /></template>
            </VButton>
            <VButton v-tooltip="t('router.remove')" size="small" text severity="secondary" :aria-label="t('router.remove')" @click="draft.fallback.splice(index, 1)">
              <template #icon><Trash2 :size="14" /></template>
            </VButton>
          </li>
        </ol>
        <VButton size="small" severity="secondary" outlined class="add" :label="t('router.chainAdd')" data-testid="router-chain-add" @click="draft.fallback.push(newTarget())">
          <template #icon><Plus :size="14" /></template>
        </VButton>
      </section>

      <section class="section" aria-labelledby="rules-heading">
        <div class="section-head">
          <div class="section-icon"><ListTree :size="18" aria-hidden="true" /></div>
          <div>
            <h3 id="rules-heading">{{ t('router.rules') }}</h3>
            <p class="muted">{{ t('router.rulesHint') }}</p>
          </div>
        </div>
        <p v-if="!draft.rules.length" class="empty" data-testid="router-rules-empty">{{ t('router.rulesEmpty') }}</p>
        <details v-for="(rule, index) in draft.rules" :key="index" class="rule" :open="openRuleId === rule.id || undefined" :data-testid="`router-rule-${rule.id}`">
          <summary class="rule-summary">
            <ChevronRight class="chevron" :size="16" aria-hidden="true" />
            <span class="rule-title">{{ rule.name || routeRuleLabel(rule.id) }}</span>
            <span class="tag" :class="{ 'tag-active': rule.enabled }">{{ t(rule.enabled ? 'router.ruleEnabled' : 'router.ruleDisabled') }}</span>
          </summary>
          <div class="rule-fields">
            <div class="rule-head">
              <VToggleSwitch v-model="rule.enabled" :input-id="`router-rule-enabled-${index}`" :aria-label="t('router.ruleEnabled')" data-testid="router-rule-enabled" />
              <VInputText v-model="rule.name" :placeholder="routeRuleLabel(rule.id)" :aria-label="t('router.ruleName')" class="grow" data-testid="router-rule-name" />
              <label v-tooltip="t('router.ruleIdHint')" class="field inline">
                <span class="muted">{{ t('router.ruleId') }}</span>
                <VInputText v-model="rule.id" :aria-label="t('router.ruleId')" class="id" data-testid="router-rule-id" />
              </label>
              <VButton v-tooltip="t('router.moveUp')" size="small" text severity="secondary" :aria-label="t('router.moveUp')" :disabled="index === 0" @click="move(draft.rules, index, -1)">
                <template #icon><ArrowUp :size="14" /></template>
              </VButton>
              <VButton v-tooltip="t('router.moveDown')" size="small" text severity="secondary" :aria-label="t('router.moveDown')" :disabled="index === draft.rules.length - 1" @click="move(draft.rules, index, 1)">
                <template #icon><ArrowDown :size="14" /></template>
              </VButton>
              <VButton v-tooltip="t('router.remove')" size="small" text severity="secondary" :aria-label="t('router.remove')" data-testid="router-rule-remove" @click="draft.rules.splice(index, 1)">
                <template #icon><Trash2 :size="14" /></template>
              </VButton>
            </div>
            <h4>{{ t('router.when') }}</h4>
            <ConditionRows v-model="rule.conditions" />
            <h4>{{ t('router.actions') }}</h4>
            <div v-for="(action, at) in rule.actions" :key="at" class="action" data-testid="router-action">
              <template v-if="actionKey(action)">
                <VSelect :model-value="actionKey(action)" :options="actionOptions" option-label="label" option-value="value" data-testid="router-action-type" @update:model-value="setActionKey(rule.actions, at, $event)" />
                <VSelect v-if="actionKey(action) === 'continue_in'" :model-value="str(actionBody(action).kind)" :options="kindOptions" option-label="label" option-value="value" data-testid="router-action-kind" @update:model-value="setActionField(rule.actions, at, 'kind', $event)" />
                <LaunchChoiceSelect v-if="actionKey(action) !== 'next_in_chain'" :model-value="str(actionBody(action).model)" :harness="actionKey(action) === 'continue_in' ? str(actionBody(action).kind) : null" field="model" data-testid="router-action-model" @update:model-value="setActionField(rule.actions, at, 'model', $event ?? '')" />
              </template>
              <code v-else v-tooltip="t('router.kept')" class="raw" data-testid="router-action-opaque">{{ JSON.stringify(action) }}</code>
              <VButton v-tooltip="t('router.remove')" size="small" text severity="secondary" :aria-label="t('router.remove')" @click="rule.actions.splice(at, 1)">
                <template #icon><Trash2 :size="14" /></template>
              </VButton>
            </div>
            <div class="rule-foot">
              <VButton size="small" severity="secondary" outlined class="add" :label="t('router.addAction')" data-testid="router-add-action" @click="rule.actions.push({ next_in_chain: {} })">
                <template #icon><Plus :size="14" /></template>
              </VButton>
              <label class="field inline">
                <span class="muted">{{ t('router.cooldown') }}</span>
                <VInputText :model-value="rule.cooldownSecs === null ? '' : String(rule.cooldownSecs)" class="num" placeholder="600" data-testid="router-rule-cooldown" @update:model-value="rule.cooldownSecs = cooldownOf($event)" />
              </label>
            </div>
          </div>
        </details>
        <VButton size="small" severity="secondary" outlined class="add" :label="t('router.ruleAdd')" data-testid="router-rule-add" @click="addRule">
          <template #icon><Plus :size="14" /></template>
        </VButton>
      </section>
      <p v-if="path" class="config-path muted">{{ t('router.configPath', { path }) }}</p>
    </template>
  </section>
</template>

<style scoped>
.router {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  width: 100%;
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-sm);
  container-type: inline-size;
}

.head,
.head-actions,
.section-head,
.rule-head,
.rule-foot,
.chain-row,
.action,
.field.inline {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.head,
.rule-foot { justify-content: space-between; }
.head, .head-actions, .rule-head, .rule-foot, .chain-row, .action { flex-wrap: wrap; }
.head-actions { flex: 0 0 auto; }

h2, h3, h4, p { margin: 0; }
h2 { font-size: var(--vr-font-size-lg); }
h3 { font-size: var(--vr-font-size-base); }
h4 { font-size: var(--vr-font-size-sm); color: var(--vr-color-text-muted); }

.page-title, .section-head > div:last-child { display: grid; gap: var(--vr-space-1); }
.muted, .summary-label { color: var(--vr-color-text-muted); }
.section-head { align-items: flex-start; }
.section-head > div:last-child { min-width: 0; }

.section-icon {
  display: grid;
  flex: 0 0 auto;
  place-items: center;
  width: 2rem;
  height: 2rem;
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  color: var(--vr-color-text-muted);
}

.section {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  min-width: 0;
  padding: var(--vr-space-3);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.factory {
  background: color-mix(in srgb, var(--vr-color-accent) 5%, var(--vr-color-surface-muted));
  border-color: color-mix(in srgb, var(--vr-color-accent) 35%, var(--vr-color-border));
}

.factory-icon, .eyebrow { color: var(--vr-color-accent); }
.eyebrow {
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
}

.executor { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: var(--vr-space-2); }
.executor-choice {
  display: grid;
  grid-template-columns: auto 1fr;
  align-items: center;
  gap: var(--vr-space-1) var(--vr-space-2);
  min-width: 0;
  padding: var(--vr-space-2) var(--vr-space-3);
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  color: inherit;
  font: inherit;
  text-align: left;
  cursor: pointer;
}
.executor-choice > strong { min-width: 0; overflow-wrap: anywhere; }
.executor-choice:disabled { cursor: default; }
.executor-choice:hover:not(:disabled), .executor-choice[aria-pressed='true'] { border-color: var(--vr-color-accent); }
.executor-choice[aria-pressed='true'] {
  background: color-mix(in srgb, var(--vr-color-accent) 10%, var(--vr-color-surface-raised));
}
.executor-choice[aria-pressed='true'] > svg { color: var(--vr-color-accent); }
.executor-choice:focus-visible, .rule-summary:focus-visible { outline: 2px solid var(--vr-color-accent); outline-offset: 2px; }

.route-summary {
  display: flex;
  align-items: baseline;
  flex-wrap: wrap;
  gap: var(--vr-space-1) var(--vr-space-3);
  padding: var(--vr-space-2) var(--vr-space-3);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.summary-label { font-weight: 600; }
.summary-content { display: flex; align-items: baseline; flex: 1 1 16rem; flex-wrap: wrap; gap: var(--vr-space-1) var(--vr-space-2); min-width: 0; overflow-wrap: anywhere; }
.tag {
  display: inline-flex;
  align-items: center;
  padding: var(--vr-space-1) var(--vr-space-2);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}
.tag-active { color: var(--vr-color-text); }
.tag-attention { color: var(--vr-color-text); border-style: dashed; }

.field.inline { flex-direction: row; }
.empty { color: var(--vr-color-text-muted); }
.field { display: flex; flex-direction: column; gap: var(--vr-space-1); min-width: 0; }
.mode-field { align-self: flex-start; max-width: 100%; }

.chain { display: flex; flex-direction: column; gap: var(--vr-space-1); margin: 0; padding: 0; list-style: none; }
.chain-row { min-width: 0; padding-block: var(--vr-space-1); }
.chain-row + .chain-row { border-top: 1px solid var(--vr-color-border); }
.chain-row > :first-child { min-width: 1.25rem; text-align: center; font-variant-numeric: tabular-nums; }

.add { align-self: flex-start; }
.grow { flex: 1 1 9rem; min-width: 0; }
.id { width: 9rem; max-width: 100%; }
.num { width: 6rem; }

.rule { min-width: 0; background: var(--vr-color-surface-muted); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); }
.rule-summary { display: flex; align-items: center; gap: var(--vr-space-2); padding: var(--vr-space-2); cursor: pointer; list-style: none; }
.rule-summary::-webkit-details-marker { display: none; }
.rule[open] .rule-summary { border-bottom: 1px solid var(--vr-color-border); }
.rule[open] .chevron { transform: rotate(90deg); }
.chevron { flex: 0 0 auto; color: var(--vr-color-text-muted); }
.rule-title { flex: 1 1 auto; min-width: 0; overflow-wrap: anywhere; }
.rule-summary .tag { flex: 0 0 auto; }
.rule-fields { display: grid; gap: var(--vr-space-2); min-width: 0; padding: var(--vr-space-2); }

.raw { max-width: min(100%, 28rem); overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.config-path { overflow-wrap: anywhere; font-size: var(--vr-font-size-xs); }

@container (max-width: 26rem) {
  .executor-choice { padding-inline: var(--vr-space-2); }
  .chain-row > :deep(.v-select), .action > :deep(.v-select) { max-width: 100%; }
}
</style>
