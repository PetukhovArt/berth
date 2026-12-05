<script setup lang="ts">
import { computed } from 'vue';
import { copyText } from '../../../shared/lib/atlassian';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import { Copy } from '../../../shared/ui/icons';
import { VButton, VDialog, VInputText, VMessage } from '../../../shared/ui/kit';
import type { MintedHook } from '../model/edit';
import FormField from './FormField.vue';

const props = defineProps<{ name: string; hook: MintedHook }>();
const visible = defineModel<boolean>('visible', { required: true });
const { t } = useI18n();

const url = computed(() => `http://127.0.0.1:${props.hook.port}${props.hook.path}`);
</script>

<template>
  <VDialog v-model:visible="visible" modal :header="t('rules.hook.title', { name })" :style="{ width: '480px', maxWidth: '95vw' }" :draggable="false">
    <div class="body" data-testid="rule-hook-dialog">
      <VMessage severity="warn" size="small">{{ t('rules.hook.once') }}</VMessage>
      <VMessage v-if="!hook.listening" severity="warn" size="small" data-testid="rule-hook-off">{{ t('rules.hook.off') }}</VMessage>
      <FormField :label="t('rules.hook.url')" input-id="rule-hook-url">
        <VInputText id="rule-hook-url" class="mono" :model-value="url" readonly data-testid="rule-hook-url" />
        <VButton severity="secondary" size="small" :label="t('rules.detail.copy')" data-testid="rule-hook-url-copy" @click="copyText(url)">
          <template #icon><Copy :size="13" /></template>
        </VButton>
      </FormField>
      <FormField :label="t('rules.hook.secret')" input-id="rule-hook-secret">
        <VInputText id="rule-hook-secret" class="mono" :model-value="hook.secret" readonly data-testid="rule-hook-secret" />
        <VButton severity="secondary" size="small" :label="t('rules.detail.copy')" data-testid="rule-hook-secret-copy" @click="copyText(hook.secret)">
          <template #icon><Copy :size="13" /></template>
        </VButton>
      </FormField>
      <p class="muted">{{ t('rules.hook.port', { port: hook.port }) }}</p>
      <DialogActions :cancel-label="t('rules.hook.done')" cancel-testid="rule-hook-done" @cancel="visible = false" />
    </div>
  </VDialog>
</template>

<style scoped>
.body {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.mono {
  flex: 1;
  min-width: 0;
  font-family: var(--vr-font-mono);
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
  line-height: 1.4;
}
</style>
