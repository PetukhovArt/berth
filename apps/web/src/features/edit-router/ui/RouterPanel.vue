<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, type Ref } from 'vue';
import { ArrowDown, ArrowUp, Bot, Check, ChevronRight, GitBranch, ListTree, Plus, Scan, SquareTerminal, Trash2 } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VSelect, VSelectButton, VToggleSwitch, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { describeError, LaunchChoiceSelect } from '../../../entities/session';
import ConditionRows from './ConditionRows.vue';
import { ROUTE_KINDS, isObject, type Json } from '../model/conditionRows';
import { draftJson, loadRouter, newRule, saveRouter, type RouterDraft } from '../model/routerFile';
import { newTarget } from '../model/routeTargets';
import { routeRuleLabel } from '../model/builtInRules';

defineProps<{ factory: boolean; routing: boolean }>();
const phone = useIsPhone();
const draft = ref(null) as Ref<RouterDraft | null>;
const path = shallowRef('');
const saved = shallowRef('');
const error = shallowRef<string | null>(null);
const busy = shallowRef(false);
const justSaved = shallowRef(false);
const openRuleId = shallowRef('');
const activeExecutor = computed(() => draft.value?.preReviewExecutor ?? 'cli');
const executorOptions = computed(() => [
  { value: 'cli', label: t('router.cliChoice'), testId: 'router-pre-review-cli', disabled: busy.value },
  { value: 'external', label: t('router.externalChoice'), testId: 'router-pre-review-external', disabled: busy.value },
]);

function chooseExecutor(executor: string | string[] | null) {
  if ((executor === 'cli' || executor === 'external') && draft.value && activeExecutor.value !== executor) {
    draft.value.preReviewExecutor = executor;
  }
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
    <header v-if="routing && (!phone || dirty || justSaved)" class="head">
      <div v-if="!phone" class="page-title">
        <h2>{{ t('router.title') }}</h2>
        <p class="muted">{{ t('router.intro') }}</p>
      </div>
      <div class="head-actions">
        <span v-if="justSaved" class="saved-note" data-testid="router-saved"><Check :size="14" aria-hidden="true" />{{ t('router.saved') }}</span>
        <VButton size="small" severity="secondary" text :label="t('router.revert')" :disabled="!dirty || busy" data-testid="router-revert" @click="reload" />
        <VButton size="small" :label="t('router.save')" :disabled="!dirty" :loading="busy" data-testid="router-save" @click="save" />
      </div>
    </header>
    <VMessage v-if="error" severity="error" data-testid="router-error">{{ error }}</VMessage>

    <template v-if="draft">
      <section v-if="factory" class="section pre-review" aria-labelledby="pre-review-heading" data-testid="router-factory-pre-review">
        <div class="pre-review-head">
          <div class="section-head">
            <div class="section-icon"><Scan :size="16" aria-hidden="true" /></div>
            <div>
              <h3 id="pre-review-heading">{{ t('router.preReview') }}</h3>
              <p class="muted">{{ t('router.preReviewChoose') }}</p>
            </div>
          </div>

          <VSelectButton
            class="executor-switch"
            variant="navigation"
            :model-value="activeExecutor"
            :options="executorOptions"
            :label="t('router.executor')"
            @update:model-value="chooseExecutor"
          >
            <template #option="{ option }">
              <SquareTerminal v-if="option.value === 'cli'" :size="14" aria-hidden="true" />
              <Bot v-else :size="14" aria-hidden="true" />
              <span>{{ option.label }}</span>
            </template>
          </VSelectButton>
        </div>

        <div class="pre-review-body">
          <div v-if="activeExecutor === 'external'" class="external-card" data-testid="router-external-summary">
            <div class="external-meta">
              <strong v-if="draft.externalReviewer.label" data-testid="router-external-identity">{{ draft.externalReviewer.label }}</strong>
              <span class="status-pill" :class="draft.externalReviewer.keyConfigured ? 'is-ready' : 'is-missing'" data-testid="router-external-status">
                <span class="status-dot" aria-hidden="true" />
                {{ t(draft.externalReviewer.keyConfigured ? 'router.externalKeyConfigured' : 'router.externalKeyMissing') }}
              </span>
            </div>
            <p class="muted">{{ t('router.externalReportHint') }}</p>
          </div>

          <template v-else>
            <template v-if="draft.preReview.length">
              <ol class="chain">
                <li v-for="(entry, index) in draft.preReview" :key="index" class="chain-row" :data-testid="`router-pre-review-${index}`">
                  <span class="row-index muted">{{ index + 1 }}</span>
                  <VSelect :model-value="entry.kind" class="row-kind" :options="kindOptions" option-label="label" option-value="value" :aria-label="t('router.preReview')" data-testid="router-pre-review-kind" @update:model-value="draft.preReview[index] = newTarget($event)" />
                  <LaunchChoiceSelect :model-value="entry.model" class="row-model" :harness="entry.kind" field="model" data-testid="router-pre-review-model" @update:model-value="entry.model = $event ?? ''" />
                  <LaunchChoiceSelect :model-value="entry.effort" class="row-effort" :harness="entry.kind" field="effort" data-testid="router-pre-review-effort" @update:model-value="entry.effort = $event ?? ''" />
                  <div class="row-actions">
                    <VIconButton :label="t('router.moveUp')" :disabled="index === 0" @click="move(draft.preReview, index, -1)">
                      <template #icon><ArrowUp :size="14" /></template>
                    </VIconButton>
                    <VIconButton :label="t('router.moveDown')" :disabled="index === draft.preReview.length - 1" @click="move(draft.preReview, index, 1)">
                      <template #icon><ArrowDown :size="14" /></template>
                    </VIconButton>
                    <VIconButton :label="t('router.remove')" @click="draft.preReview.splice(index, 1)">
                      <template #icon><Trash2 :size="14" /></template>
                    </VIconButton>
                  </div>
                </li>
              </ol>
              <div class="pre-review-list-foot">
                <VButton size="small" severity="secondary" outlined class="add" :label="t('router.preReviewAdd')" data-testid="router-pre-review-add" @click="draft.preReview.push(newTarget())">
                  <template #icon><Plus :size="14" /></template>
                </VButton>
                <p class="hint muted">{{ t('router.preReviewHint') }}</p>
              </div>
            </template>

            <div v-else class="pre-review-empty">
              <div class="empty-copy">
                <p>{{ t('router.preReviewDefault') }}</p>
                <p class="hint muted">{{ t('router.preReviewHint') }}</p>
              </div>
              <VButton size="small" severity="secondary" outlined class="add" :label="t('router.preReviewAdd')" data-testid="router-pre-review-add" @click="draft.preReview.push(newTarget())">
                <template #icon><Plus :size="14" /></template>
              </VButton>
            </div>
          </template>
        </div>

        <footer v-if="!routing && (dirty || justSaved)" class="pre-review-actions">
          <span v-if="justSaved" class="saved-note" data-testid="router-saved"><Check :size="14" aria-hidden="true" />{{ t('router.saved') }}</span>
          <VButton size="small" severity="secondary" text :label="t('router.revert')" :disabled="!dirty || busy" data-testid="router-revert" @click="reload" />
          <VButton size="small" :label="t('router.save')" :disabled="!dirty" :loading="busy" data-testid="router-save" @click="save" />
        </footer>
      </section>

      <section v-if="routing" class="section" aria-labelledby="fallback-heading" data-testid="router-chain">
        <div class="section-head">
          <div class="section-icon"><GitBranch :size="16" aria-hidden="true" /></div>
          <div>
            <h3 id="fallback-heading">{{ t('router.chain') }}</h3>
            <p class="muted">{{ t('router.chainHint') }}</p>
          </div>
        </div>
        <label class="vr-form-field mode-field">
          <span>{{ t('router.mode') }}</span>
          <VSelect v-model="draft.mode" class="vr-wrap-select" :options="modeOptions" option-label="label" option-value="value" data-testid="router-mode" />
        </label>
        <p v-if="!draft.fallback.length" class="empty" data-testid="router-chain-empty">{{ t('router.chainEmpty') }}</p>
        <ol v-else class="chain">
          <li v-for="(entry, index) in draft.fallback" :key="index" class="chain-row" :data-testid="`router-chain-${index}`">
            <span class="row-index muted">{{ index + 1 }}</span>
            <VSelect :model-value="entry.kind" class="row-kind" :options="kindOptions" option-label="label" option-value="value" :aria-label="t('router.chain')" data-testid="router-chain-kind" @update:model-value="draft.fallback[index] = newTarget($event)" />
            <LaunchChoiceSelect :model-value="entry.model" class="row-model" :harness="entry.kind" field="model" data-testid="router-chain-model" @update:model-value="entry.model = $event ?? ''" />
            <LaunchChoiceSelect :model-value="entry.effort" class="row-effort" :harness="entry.kind" field="effort" data-testid="router-chain-effort" @update:model-value="entry.effort = $event ?? ''" />
            <div class="row-actions">
              <VIconButton :label="t('router.moveUp')" :disabled="index === 0" @click="move(draft.fallback, index, -1)">
                <template #icon><ArrowUp :size="14" /></template>
              </VIconButton>
              <VIconButton :label="t('router.moveDown')" :disabled="index === draft.fallback.length - 1" @click="move(draft.fallback, index, 1)">
                <template #icon><ArrowDown :size="14" /></template>
              </VIconButton>
              <VIconButton :label="t('router.remove')" @click="draft.fallback.splice(index, 1)">
                <template #icon><Trash2 :size="14" /></template>
              </VIconButton>
            </div>
          </li>
        </ol>
        <VButton size="small" severity="secondary" outlined class="add" :label="t('router.chainAdd')" data-testid="router-chain-add" @click="draft.fallback.push(newTarget())">
          <template #icon><Plus :size="14" /></template>
        </VButton>
      </section>

      <section v-if="routing" class="section" aria-labelledby="rules-heading">
        <div class="section-head">
          <div class="section-icon"><ListTree :size="16" aria-hidden="true" /></div>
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
              <VIconButton :label="t('router.moveUp')" :disabled="index === 0" @click="move(draft.rules, index, -1)">
                <template #icon><ArrowUp :size="14" /></template>
              </VIconButton>
              <VIconButton :label="t('router.moveDown')" :disabled="index === draft.rules.length - 1" @click="move(draft.rules, index, 1)">
                <template #icon><ArrowDown :size="14" /></template>
              </VIconButton>
              <VIconButton :label="t('router.remove')" data-testid="router-rule-remove" @click="draft.rules.splice(index, 1)">
                <template #icon><Trash2 :size="14" /></template>
              </VIconButton>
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
              <VIconButton :label="t('router.remove')" @click="rule.actions.splice(at, 1)">
                <template #icon><Trash2 :size="14" /></template>
              </VIconButton>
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
      <p v-if="routing && path" class="config-path muted">{{ t('router.configPath', { path }) }}</p>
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
.action,
.field.inline {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.head,
.rule-foot { justify-content: space-between; }
.head, .head-actions, .rule-head, .rule-foot, .action { flex-wrap: wrap; }
.head-actions { flex: 0 0 auto; }

.saved-note {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  color: var(--vr-color-success);
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
}

h2, h3, h4, p { margin: 0; }
h2 { font-size: var(--vr-font-size-lg); }
h3 { font-size: var(--vr-font-size-base); font-weight: 600; }
h4 { font-size: var(--vr-font-size-sm); color: var(--vr-color-text-muted); }

.page-title, .section-head > div:last-child { display: grid; gap: var(--vr-space-1); }
.muted { color: var(--vr-color-text-muted); text-wrap: pretty; }
.hint { font-size: var(--vr-font-size-xs); line-height: 1.45; text-wrap: pretty; }
.section-head { align-items: flex-start; min-width: 0; }
.section-head > div:last-child { min-width: 0; }

.section-icon {
  display: grid;
  flex: 0 0 auto;
  place-items: center;
  width: 2rem;
  height: 2rem;
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  color: var(--vr-color-text-muted);
}

.section {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  min-width: 0;
  padding: var(--vr-space-4);
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
}

.pre-review-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--vr-space-3);
}

.pre-review-head > .section-head {
  flex: 1 1 16rem;
}

.executor-switch {
  --vr-segmented-pad: var(--vr-space-3);
  flex: 0 0 auto;
  white-space: nowrap;
}

.executor-switch :deep(.vr-segmented-option) {
  gap: var(--vr-space-2);
}

.pre-review-body {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  padding-top: var(--vr-space-3);
  border-top: 1px solid var(--vr-color-border);
}

.external-card {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3);
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-md);
}

.external-meta {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.status-pill {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
  padding: 2px var(--vr-space-2);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-full);
  background: var(--vr-color-surface);
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
}

.status-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--vr-color-text-muted);
}

.status-pill.is-ready .status-dot {
  background: var(--vr-color-success);
}

.status-pill.is-missing {
  border-color: color-mix(in srgb, var(--vr-color-conflict) 45%, var(--vr-color-border));
}

.status-pill.is-missing .status-dot {
  background: var(--vr-color-conflict);
}

.pre-review-empty {
  display: flex;
  align-items: center;
  justify-content: space-between;
  flex-wrap: wrap;
  gap: var(--vr-space-3);
}

.empty-copy {
  display: grid;
  flex: 1 1 18rem;
  gap: var(--vr-space-1);
  min-width: 0;
}

.pre-review-list-foot {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--vr-space-2) var(--vr-space-3);
}

.pre-review-list-foot .hint {
  flex: 1 1 16rem;
}

.pre-review-actions {
  display: flex;
  align-items: center;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
  padding-top: var(--vr-space-3);
  border-top: 1px solid var(--vr-color-border);
}

.tag {
  display: inline-flex;
  align-items: center;
  padding: 2px var(--vr-space-2);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}
.tag-active { color: var(--vr-color-text); }

.empty { color: var(--vr-color-text-muted); }
.mode-field { align-self: flex-start; max-width: 100%; }

.chain { display: flex; flex-direction: column; gap: var(--vr-space-1); margin: 0; padding: 0; list-style: none; }
.chain-row {
  display: grid;
  grid-template-columns: 1.5rem minmax(7rem, 9rem) minmax(0, 1.4fr) minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  padding-block: var(--vr-space-2);
}
.chain-row + .chain-row { border-top: 1px solid var(--vr-color-border); }
.row-kind, .row-model, .row-effort { width: 100%; min-width: 0; }
.row-index { text-align: center; font-variant-numeric: tabular-nums; }
.row-actions { display: inline-flex; align-items: center; gap: var(--vr-space-1); }

.add { align-self: flex-start; flex: 0 0 auto; }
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

@container (max-width: 40rem) {
  .executor-switch { width: 100%; }
  .chain-row {
    grid-template-columns: 1.5rem minmax(0, 1fr) auto;
    grid-template-areas:
      'index kind actions'
      'model model model'
      'effort effort effort';
  }
  .row-index { grid-area: index; }
  .row-kind { grid-area: kind; }
  .row-actions { grid-area: actions; }
  .row-model { grid-area: model; }
  .row-effort { grid-area: effort; }
}

@container (max-width: 26rem) {
  .section { padding: var(--vr-space-3); }
  .executor-switch { --vr-segmented-pad: var(--vr-space-2); }
  .action > :deep(.v-select) { max-width: 100%; }
}
</style>
