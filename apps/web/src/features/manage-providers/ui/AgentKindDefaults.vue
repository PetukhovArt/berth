<script setup lang="ts">
import { computed } from 'vue';
import { agentKindDefaults, LaunchChoiceSelect, useLaunchChoices } from '../../../entities/session';
import type { AgentKindDefault, DefaultAgentKind } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton } from '../../../shared/ui/kit';

const props = defineProps<{ kind: DefaultAgentKind }>();
const { t } = useI18n();
const { values, setMany } = useSettings();
const configured = computed(() => agentKindDefaults(values.value, props.kind));
const isDefaultKind = computed(() => props.kind === values.value['sessions.default_kind']);
const kindLabel = computed(() => t(`settings.def.sessionsDefaultKind.${props.kind}`));
const canReset = computed(() => Boolean(configured.value.model?.trim() || configured.value.effort?.trim() || (isDefaultKind.value && (
  values.value['sessions.default_model'].trim() || values.value['sessions.default_effort'].trim()
))));
const { knownEffortsFor } = useLaunchChoices(() => props.kind);

function save(defaults: AgentKindDefault) {
  setMany({
    'sessions.agent_kind_defaults': { ...values.value['sessions.agent_kind_defaults'], [props.kind]: defaults },
    ...(isDefaultKind.value ? {
      'sessions.default_model': defaults.model?.trim() ?? '',
      'sessions.default_effort': defaults.effort?.trim() ?? '',
    } : {}),
  });
}

function pickModel(value: string | null) {
  const model = value?.trim() ?? '';
  const effort = configured.value.effort?.trim();
  const efforts = knownEffortsFor(model || null);
  save({ model, effort: effort && (!efforts || efforts.includes(effort)) ? effort : '' });
}

function pickEffort(value: string | null) {
  save({ ...configured.value, effort: value?.trim() ?? '' });
}
</script>

<template>
  <div class="agent-defaults">
    <span :id="`agent-${kind}-defaults-kind`" hidden>{{ kindLabel }}</span>
    <div v-for="field in (['model', 'effort'] as const)" :key="field" class="vr-form-field">
      <label :id="`agent-${kind}-default-${field}-label`" :for="`agent-${kind}-default-${field}`">{{ t(`agents.launchChoice.${field}`) }}</label>
      <div class="choice-row">
        <LaunchChoiceSelect
          class="choice"
          :model-value="configured[field] ?? null"
          :harness="kind"
          :field="field"
          :model="configured.model"
          :input-id="`agent-${kind}-default-${field}`"
          :aria-labelledby="`agent-${kind}-default-${field}-label agent-${kind}-defaults-kind`"
          :aria-describedby="`agent-${kind}-default-${field}-source`"
          :data-testid="`agent-${kind}-default-${field}`"
          explicit-cli-default
          @update:model-value="field === 'model' ? pickModel($event) : pickEffort($event)"
        />
        <VButton
          v-if="field === 'effort'"
          :label="t('settings.resetLabel')"
          :aria-label="t('settings.providers.resetKindDefaults', { kind: kindLabel })"
          :disabled="!canReset"
          size="small"
          severity="secondary"
          outlined
          :data-testid="`agent-${kind}-defaults-reset`"
          @click="save({})"
        />
      </div>
      <span :id="`agent-${kind}-default-${field}-source`" class="source" :data-testid="`agent-${kind}-default-${field}-source`">
        {{ t(configured[field]?.trim() ? 'settings.providers.kindDefaultSource' : 'settings.providers.cliDefaultSource') }}
      </span>
    </div>
  </div>
</template>

<style scoped>
.agent-defaults {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.vr-form-field {
  flex: 1 1 10rem;
}

.choice-row {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.choice {
  flex: 1;
  min-width: 0;
}

.source {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}
</style>
