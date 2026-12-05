<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { Plus, X } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VSelectButton, VTag, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import type { AccountView, HubAccess, ModelChange, ModelRate } from '../../../entities/session';
import type { ModelAccessState } from '../model/modelAccess';
import { kindLabel } from '../lib/labels';

const props = defineProps<{ hub: string; models: NonNullable<HubAccess['models']>; manage: boolean; access: ModelAccessState }>();

const FORM = 'account-form';
const API = 'anthropic';

type TeamKind = 'gateway' | 'service_account';
type RateRow = { prefix: string; input: string; output: string; cache: Omit<ModelRate, 'input' | 'output'> };
type Draft = { id: string | null; name: string; kind: TeamKind; baseUrl: string; secret: string; secretTail: string | null; models: string; workspaces: string; rates: RateRow[] };

const draft = shallowRef<Draft | null>(null);
const confirming = shallowRef<string | null>(null);

const kindOptions = computed(() => [
  { label: kindLabel('gateway'), value: 'gateway' },
  { label: kindLabel('service_account'), value: 'service_account' },
]);

const saving = computed(() => props.access.busy.value.has(FORM));
const splitList = (text: string) => text.split(',').map((item) => item.trim()).filter(Boolean);
const rateText = (value: number) => String(value);

function startNew() {
  draft.value = { id: null, name: '', kind: 'gateway', baseUrl: '', secret: '', secretTail: null, models: '', workspaces: '', rates: [] };
}

function startEdit(account: AccountView) {
  draft.value = {
    id: account.id,
    name: account.name,
    kind: account.kind === 'service_account' ? 'service_account' : 'gateway',
    baseUrl: account.baseUrl ?? '',
    secret: '',
    secretTail: account.secretTail,
    models: account.models.join(', '),
    workspaces: account.workspaces.join(', '),
    rates: Object.entries(account.rates).map(([prefix, rate]) => ({ prefix, input: rateText(rate.input), output: rateText(rate.output), cache: { cache_read: rate.cache_read, cache_write_5m: rate.cache_write_5m, cache_write_1h: rate.cache_write_1h } })),
  };
}

function update(patch: Partial<Draft>) {
  if (draft.value) draft.value = { ...draft.value, ...patch };
}

function updateRate(index: number, patch: Partial<RateRow>) {
  const current = draft.value;
  if (current) update({ rates: current.rates.map((row, i) => (i === index ? { ...row, ...patch } : row)) });
}

const addRate = () => update({ rates: [...(draft.value?.rates ?? []), { prefix: '', input: '', output: '', cache: {} }] });
const removeRate = (index: number) => update({ rates: (draft.value?.rates ?? []).filter((_, i) => i !== index) });

function ratesOf(rows: RateRow[]): Record<string, ModelRate> {
  return Object.fromEntries(
    rows.flatMap((row): [string, ModelRate][] => {
      const input = Number(row.input);
      const output = Number(row.output);
      return row.prefix.trim() && Number.isFinite(input) && Number.isFinite(output) && row.input.trim() && row.output.trim() ? [[row.prefix.trim(), { ...row.cache, input, output }]] : [];
    }),
  );
}

async function save() {
  const current = draft.value;
  const name = current?.name.trim();
  if (!current || !name || saving.value) return;
  const changes: ModelChange[] = [
    {
      SaveAccount: {
        id: current.id,
        account: { name, kind: current.kind, api: API, models: splitList(current.models), workspaces: splitList(current.workspaces), rates: ratesOf(current.rates) },
        base_url: current.kind === 'gateway' ? current.baseUrl.trim() || null : null,
      },
    },
  ];
  if (current.secret) changes.push({ SetSecret: { account: name, secret: current.secret } });
  if (await props.access.run(FORM, props.hub, ...changes)) draft.value = null;
}

const setOn = (account: AccountView, on: boolean) => void props.access.run(account.id, props.hub, { SetAccountStatus: { account: account.name, status: on ? 'on' : 'off' } });

async function remove(account: AccountView) {
  if (confirming.value !== account.id) {
    confirming.value = account.id;
    return;
  }
  confirming.value = null;
  await props.access.run(account.id, props.hub, { DeleteAccount: { account: account.name } });
}
</script>

<template>
  <div class="accounts" data-testid="model-access-accounts">
    <h4 class="head">
      {{ t('access.settings.accounts') }}
      <VButton v-if="manage" :label="t('access.settings.newAccount')" size="small" severity="secondary" text data-testid="model-access-account-new" @click="startNew">
        <template #icon><Plus :size="14" /></template>
      </VButton>
    </h4>
    <p v-if="!models.accounts.length" class="muted" data-testid="model-access-accounts-empty">{{ t('access.settings.noAccounts') }}</p>
    <ul v-else class="list">
      <li v-for="account in models.accounts" :key="account.id" class="account" :data-testid="`model-access-account-${account.name}`">
        <div class="line">
          <span v-tooltip="account.name" class="name">{{ account.name }}</span>
          <VTag :value="kindLabel(account.kind)" severity="secondary" rounded />
          <VTag :value="account.on ? t('access.settings.on') : t('access.settings.off')" :severity="account.on ? 'success' : 'secondary'" rounded />
          <span class="spacer" />
          <template v-if="manage">
            <VButton :label="t('access.settings.edit')" size="small" severity="secondary" text :disabled="access.busy.value.has(account.id)" @click="startEdit(account)" />
            <VButton :label="account.on ? t('access.settings.turnOff') : t('access.settings.turnOn')" size="small" severity="secondary" text :disabled="access.busy.value.has(account.id)" @click="setOn(account, !account.on)" />
            <VButton
              :label="confirming === account.id ? t('access.settings.deleteConfirm') : t('access.settings.delete')"
              size="small"
              severity="danger"
              text
              :disabled="access.busy.value.has(account.id)"
              :data-testid="`model-access-account-delete-${account.name}`"
              @click="remove(account)"
            />
          </template>
        </div>
        <p class="muted">
          <span v-if="account.baseUrl" class="mono">{{ account.baseUrl }}</span>
          {{ account.hasSecret ? t('access.settings.secretTail', { tail: account.secretTail ?? '' }) : t('access.settings.noSecret') }}
        </p>
        <p v-if="confirming === account.id" class="muted">{{ t('access.settings.deleteHint', { name: account.name }) }}</p>
        <VMessage v-if="account.leasedToRevoked" severity="warn" size="small">{{ t('access.settings.rotate') }}</VMessage>
        <VMessage v-if="access.errors.value.get(account.id)" severity="error" size="small">{{ access.errors.value.get(account.id) }}</VMessage>
      </li>
    </ul>
    <form v-if="draft" class="form" data-testid="model-access-account-form" @submit.prevent="save">
      <label class="field">
        <span>{{ t('access.settings.name') }}</span>
        <VInputText :model-value="draft.name" class="mono" autocomplete="off" :disabled="saving || !!draft.id" data-testid="model-access-account-name" @update:model-value="update({ name: String($event ?? '') })" />
      </label>
      <div class="field">
        <span>{{ t('access.settings.kind') }}</span>
        <VSelectButton :model-value="draft.kind" :options="kindOptions" :label="t('access.settings.kind')" @update:model-value="update({ kind: $event === 'service_account' ? 'service_account' : 'gateway' })" />
      </div>
      <label v-if="draft.kind === 'gateway'" class="field">
        <span>{{ t('access.settings.baseUrl') }}</span>
        <VInputText :model-value="draft.baseUrl" class="mono" autocomplete="off" placeholder="https://" :disabled="saving" data-testid="model-access-account-url" @update:model-value="update({ baseUrl: String($event ?? '') })" />
      </label>
      <label class="field">
        <span>{{ t('access.settings.secret') }}</span>
        <VInputText
          :model-value="draft?.secret ?? ''"
          type="password"
          autocomplete="new-password"
          :placeholder="draft?.secretTail ? t('access.settings.secretReplace', { tail: draft?.secretTail ?? '' }) : ''"
          :disabled="saving"
          data-testid="model-access-account-secret"
          @update:model-value="update({ secret: String($event ?? '') })"
        />
      </label>
      <label class="field">
        <span>{{ t('access.settings.models') }} <span class="muted">{{ t('access.settings.modelsHint') }}</span></span>
        <VInputText :model-value="draft?.models ?? ''" class="mono" autocomplete="off" :disabled="saving" @update:model-value="update({ models: String($event ?? '') })" />
      </label>
      <label class="field">
        <span>{{ t('access.settings.workspaces') }} <span class="muted">{{ t('access.settings.workspacesHint') }}</span></span>
        <VInputText :model-value="draft?.workspaces ?? ''" autocomplete="off" :disabled="saving" @update:model-value="update({ workspaces: String($event ?? '') })" />
      </label>
      <div class="field">
        <span>{{ t('access.settings.rates') }}</span>
        <div v-for="(row, index) in draft?.rates ?? []" :key="index" class="rate">
          <VInputText :model-value="row.prefix" class="mono" :aria-label="t('access.settings.ratePrefix')" :placeholder="t('access.settings.ratePrefix')" @update:model-value="updateRate(index, { prefix: String($event ?? '') })" />
          <VInputText :model-value="row.input" class="num" inputmode="decimal" :aria-label="t('access.settings.rateInput')" :placeholder="t('access.settings.rateInput')" @update:model-value="updateRate(index, { input: String($event ?? '') })" />
          <VInputText :model-value="row.output" class="num" inputmode="decimal" :aria-label="t('access.settings.rateOutput')" :placeholder="t('access.settings.rateOutput')" @update:model-value="updateRate(index, { output: String($event ?? '') })" />
          <VButton severity="secondary" text size="small" :aria-label="t('access.settings.rateRemove')" @click="removeRate(index)">
            <template #icon><X :size="14" /></template>
          </VButton>
        </div>
        <div>
          <VButton :label="t('access.settings.rateAdd')" size="small" severity="secondary" text @click="addRate">
            <template #icon><Plus :size="14" /></template>
          </VButton>
        </div>
      </div>
      <VMessage v-if="access.errors.value.get(FORM)" severity="error" size="small" data-testid="model-access-account-error">{{ access.errors.value.get(FORM) }}</VMessage>
      <div class="actions">
        <VButton type="submit" :label="t('access.settings.save')" size="small" :loading="saving" :disabled="!draft?.name.trim() || saving" data-testid="model-access-account-save" />
        <VButton :label="t('common.cancel')" size="small" severity="secondary" text :disabled="saving" @click="draft = null" />
      </div>
    </form>
  </div>
</template>

<style scoped>
.accounts {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 0;
}

.head {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  margin: 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.list {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 0;
  list-style: none;
}

.account {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  padding: var(--vr-space-2) 0;
  border-top: 1px solid var(--vr-color-border);
}

.line {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.name {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.spacer {
  flex: 1;
}

.muted {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  color: var(--vr-color-text-muted);
}

.mono {
  font-family: var(--vr-font-mono);
}

.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  padding: var(--vr-space-3);
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-md);
}

.field {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.rate {
  display: flex;
  gap: var(--vr-space-2);
  align-items: center;
}

.rate .mono {
  flex: 1;
  min-width: 0;
}

.num {
  width: 6rem;
}

.actions {
  display: flex;
  gap: var(--vr-space-2);
}
</style>
