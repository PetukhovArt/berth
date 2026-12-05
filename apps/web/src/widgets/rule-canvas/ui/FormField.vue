<script setup lang="ts">
defineProps<{ label: string; hint?: string; errors?: readonly string[]; inputId?: string }>();
</script>

<template>
  <div class="field" :data-invalid="errors?.length ? true : undefined">
    <label class="label" :for="inputId">{{ label }}<span v-if="hint" class="hint">{{ hint }}</span></label>
    <div class="control"><slot /></div>
    <p v-for="(error, index) in errors" :key="index" class="error" role="alert" data-testid="rule-field-error">{{ error }}</p>
  </div>
</template>

<style scoped>
.field {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.label {
  display: flex;
  align-items: baseline;
  gap: 6px;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  font-weight: 500;
}

.hint {
  color: var(--vr-color-text-subtle);
  font-weight: 400;
}

.control {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.control > :deep(:is(input, textarea, [data-field-grow])) {
  flex: 1;
  min-width: 0;
}

.field[data-invalid] .control {
  padding-left: var(--vr-space-2);
  box-shadow: inset 2px 0 0 var(--vr-status-crashed);
}

.error {
  margin: 0;
  color: var(--vr-status-crashed);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}
</style>
