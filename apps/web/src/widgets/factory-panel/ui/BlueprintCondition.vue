<script setup lang="ts">
import { t } from '../../../shared/lib/i18n/i18n';
import { VInputText, VSelect, VTextarea } from '../../../shared/ui/kit';
import type { When } from '../model/blueprint';

defineProps<{ condition: When; stages: string[]; current?: string }>();
</script>

<template>
  <label class="vr-form-field">
    <span>{{ t('factory.inspector.reportFrom') }}</span>
    <VSelect :model-value="condition.stage" :options="stages" :placeholder="current" :show-clear="!!current"
      :aria-label="t('factory.inspector.reportFrom')" @update:model-value="condition.stage = $event || undefined" />
  </label>
  <label class="vr-form-field">
    <span>{{ t('factory.inspector.field') }}</span>
    <VInputText v-model="condition.field" required placeholder="status" data-testid="factory-condition-field" />
  </label>
  <label class="vr-form-field">
    <span>{{ t('factory.inspector.values') }}</span>
    <VTextarea :model-value="condition.in.join('\n')" rows="2" required data-testid="factory-condition-values"
      @update:model-value="condition.in = ($event ?? '').split('\n')" @blur="condition.in = condition.in.filter(Boolean)" />
  </label>
</template>
