<script setup lang="ts">
import { VInputText, VTextarea } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import DialogActions from '../../../shared/ui/DialogActions.vue';

defineProps<{
  commit?: boolean;
  create?: boolean;
  label: string;
  testid: string;
  valid: boolean;
  busy: boolean;
}>();

const emit = defineEmits<{ submit: []; cancel: [] }>();
const message = defineModel<string>('message', { required: true });
const title = defineModel<string>('title', { required: true });
const description = defineModel<string>('description', { required: true });
</script>

<template>
  <form class="git-step-form" :data-testid="`${testid}-form`" @submit.prevent="valid && emit('submit')">
    <label v-if="commit" class="vr-form-field">
      <span>{{ t('gitStep.commitMessage') }}</span>
      <VInputText v-model="message" :data-testid="`${testid}-message`" autofocus />
    </label>
    <template v-if="create">
      <label class="vr-form-field">
        <span>{{ t('gitStep.requestTitle') }}</span>
        <VInputText v-model="title" :data-testid="`${testid}-title`" />
      </label>
      <label class="vr-form-field">
        <span>{{ t('gitStep.requestDescription') }}</span>
        <VTextarea v-model="description" rows="3" :data-testid="`${testid}-description`" />
      </label>
    </template>
    <DialogActions :cancel-label="t('gitStep.cancel')" :confirm-label="label" submit focus="none" :disabled="!valid" :busy="busy" :confirm-testid="`${testid}-submit`" @cancel="emit('cancel')" />
  </form>
</template>

<style scoped>
.git-step-form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}
</style>
