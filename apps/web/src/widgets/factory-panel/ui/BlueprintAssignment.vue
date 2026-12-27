<script setup lang="ts">
import { useProjectScope } from '../model/project-scope';
import { computed } from 'vue';
import { LaunchModelEffortPicker } from '../../../entities/session';
import { ROUTE_KINDS } from '../../../features/edit-router';
import { t } from '../../../shared/lib/i18n/i18n';
import { profileFamily } from '../../../shared/api/providers';
import { VInputText, VSelect } from '../../../shared/ui/kit';
import type { Assignment } from '../model/blueprint';

const props = defineProps<{ target?: Assignment; label: string; prefix: string; required?: boolean; accounts?: boolean }>();
const emit = defineEmits<{ change: [value: Assignment | undefined] }>();
const providers = useProjectScope()?.projectProviders;
const available = computed(() => providers?.value.filter(p => profileFamily(p.id) === props.target?.harness) ?? []);
</script>

<template>
  <label class="vr-form-field">
    <span>{{ label }}</span>
    <VSelect :model-value="target?.harness" :options="[...ROUTE_KINDS]" :show-clear="!required" :placeholder="t('factory.inspector.inherit')"
      :aria-label="label" :data-testid="prefix + '-harness'" @update:model-value="emit('change', $event ? { harness: $event } : undefined)" />
  </label>
  <template v-if="target">
    <label v-if="props.accounts || target.profile" class="vr-form-field">
      <span>{{ t('factory.flow.account') }}</span>
      <VSelect v-if="available.length" :model-value="target.profile" :options="available" option-label="name" option-value="id" show-clear
        :placeholder="target.profile || t('factory.flow.default')" :data-testid="prefix + '-profile'" @update:model-value="target.profile = $event || undefined" />
      <VInputText v-else :model-value="target.profile" :placeholder="t('factory.flow.providerId')" :data-testid="prefix + '-profile'"
        @update:model-value="target.profile = $event?.trim() || undefined" />
    </label>
    <LaunchModelEffortPicker :harness="target.harness" :model="target.model" :effort="target.effort"
      :trigger-testid="prefix + '-agent-pair'" @change="Object.assign(target, $event)" />
  </template>
</template>
