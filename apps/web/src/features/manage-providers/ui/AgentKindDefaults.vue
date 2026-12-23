<script setup lang="ts">
import { computed } from 'vue';
import { agentKindDefaults, LaunchChoiceSelect, useLaunchChoices } from '../../../entities/session';
import type { AgentKindDefault, DefaultAgentKind } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton } from '../../../shared/ui/kit';

const props = defineProps<{ kind: DefaultAgentKind }>();
const { t } = useI18n();
const { values, set } = useSettings();
const configured = computed(() => agentKindDefaults(values.value, props.kind));
const { knownEffortsFor } = useLaunchChoices(() => props.kind);

function save(defaults: AgentKindDefault) {
  set('sessions.agent_kind_defaults', { ...values.value['sessions.agent_kind_defaults'], [props.kind]: defaults });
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
    <div v-for="field in (['model', 'effort'] as const)" :key="field" class="vr-form-field">
      <label :for="`agent-${kind}-default-${field}`">{{ t(`agents.launchChoice.${field}`) }}</label>
      <LaunchChoiceSelect
        :model-value="configured[field] ?? null"
        :harness="kind"
        :field="field"
        :model="configured.model"
        :input-id="`agent-${kind}-default-${field}`"
        :data-testid="`agent-${kind}-default-${field}`"
        explicit-cli-default
        @update:model-value="field === 'model' ? pickModel($event) : pickEffort($event)"
      />
      <span class="source" :data-testid="`agent-${kind}-default-${field}-source`">
        {{ t(configured[field]?.trim() ? 'settings.providers.kindDefaultSource' : 'settings.providers.cliDefaultSource') }}
      </span>
    </div>
    <VButton
      :label="t('settings.resetLabel')"
      :disabled="!configured.model?.trim() && !configured.effort?.trim()"
      size="small"
      severity="secondary"
      outlined
      :data-testid="`agent-${kind}-defaults-reset`"
      @click="save({})"
    />
  </div>
</template>

<style scoped>
.agent-defaults {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.vr-form-field {
  flex: 1 1 10rem;
  min-width: 0;
}

.source {
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}
</style>
