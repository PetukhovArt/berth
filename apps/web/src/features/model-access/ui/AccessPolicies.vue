<script setup lang="ts">
import { computed } from 'vue';
import { VButton, VCheckbox, VMessage, VSelect } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { ACCESS_KINDS, type AccessKind, type AccessPolicy, type HubAccess } from '../../../entities/session';
import type { ModelAccessState } from '../model/modelAccess';
import { kindLabel } from '../lib/labels';

const props = defineProps<{ hub: string; models: NonNullable<HubAccess['models']>; workspaces: { id: string; name: string }[]; manage: boolean; access: ModelAccessState }>();

const ORG = 'org';

type Row = { scope: string; name: string; policy: AccessPolicy | null };

const rows = computed<Row[]>(() => [
  { scope: ORG, name: t('access.settings.organization'), policy: props.models.policies.find((policy) => policy.scope === ORG) ?? null },
  ...props.workspaces.map((workspace) => {
    const scope = `workspace:${workspace.id}`;
    return { scope, name: workspace.name, policy: props.models.policies.find((policy) => policy.scope === scope) ?? null };
  }),
]);

const defaultOptions = computed(() => [{ label: t('access.settings.noDefault'), value: '' }, ...props.models.accounts.map((account) => ({ label: account.name, value: account.name }))]);

const orgKinds = computed(() => rows.value[0]?.policy?.kinds ?? [...ACCESS_KINDS]);

function save(row: Row, kinds: AccessKind[], defaultAccount: string | null) {
  void props.access.run(row.scope, props.hub, { SetPolicy: { scope: row.scope, kinds, default_account: defaultAccount } });
}

function toggle(row: Row, kind: AccessKind, on: boolean) {
  const current = row.policy?.kinds ?? orgKinds.value;
  const kinds = ACCESS_KINDS.filter((item) => (item === kind ? on : current.includes(item)));
  save(row, kinds, row.policy?.default_account ?? null);
}

function pickDefault(row: Row, value: unknown) {
  save(row, row.policy?.kinds ?? orgKinds.value, typeof value === 'string' && value ? value : null);
}

const clear = (row: Row) => void props.access.run(row.scope, props.hub, { ClearPolicy: { scope: row.scope } });

const allowedText = (row: Row) => (row.policy ? row.policy.kinds.map(kindLabel).join(', ') || t('access.settings.nothing') : t('access.settings.inherits'));
</script>

<template>
  <div class="policies" data-testid="model-access-policies">
    <h4 class="head">{{ manage ? t('access.settings.policies') : t('access.settings.applies') }}</h4>
    <div v-for="row in rows" :key="row.scope" class="row" :data-testid="`model-access-policy-${row.scope}`">
      <span class="name">{{ row.name }}</span>
      <template v-if="!manage">
        <span class="muted">{{ allowedText(row) }}</span>
        <span v-if="row.policy?.default_account" class="mono">{{ row.policy.default_account }}</span>
      </template>
      <template v-else-if="row.policy || row.scope === ORG">
        <label v-for="kind in ACCESS_KINDS" :key="kind" class="kind">
          <VCheckbox
            :model-value="(row.policy?.kinds ?? ACCESS_KINDS).includes(kind)"
            :aria-label="`${row.name}: ${kindLabel(kind)}`"
            :disabled="access.busy.value.has(row.scope)"
            :data-testid="`model-access-kind-${row.scope}-${kind}`"
            @update:model-value="toggle(row, kind, $event === true)"
          />
          <span>{{ kindLabel(kind) }}</span>
        </label>
        <VSelect
          :model-value="row.policy?.default_account ?? ''"
          :options="defaultOptions"
          option-label="label"
          option-value="value"
          class="default"
          :aria-label="t('access.settings.defaultAccount')"
          :disabled="access.busy.value.has(row.scope)"
          :data-testid="`model-access-default-${row.scope}`"
          @update:model-value="pickDefault(row, $event)"
        />
        <VButton v-if="row.scope !== ORG" :label="t('access.settings.clear')" size="small" severity="secondary" text :disabled="access.busy.value.has(row.scope)" @click="clear(row)" />
      </template>
      <template v-else>
        <span class="muted">{{ t('access.settings.inherits') }}</span>
        <VButton :label="t('access.settings.setHere')" size="small" severity="secondary" text :data-testid="`model-access-set-${row.scope}`" @click="save(row, orgKinds, null)" />
      </template>
      <VMessage v-if="access.errors.value.get(row.scope)" class="error" severity="error" size="small">{{ access.errors.value.get(row.scope) }}</VMessage>
    </div>
  </div>
</template>

<style scoped>
.policies {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 0;
}

.head {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2) var(--vr-space-3);
  padding: var(--vr-space-1) 0;
  border-top: 1px solid var(--vr-color-border);
}

.name {
  flex: 0 0 9rem;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: var(--vr-font-size-sm);
}

.kind {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-sm);
}

.default {
  width: 11rem;
}

.muted {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.mono {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
}

.error {
  flex-basis: 100%;
}

:root[data-vr-viewport='phone'] .name {
  flex-basis: 100%;
}
</style>
