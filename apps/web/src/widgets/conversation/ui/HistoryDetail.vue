<script setup lang="ts">
import { shallowRef, useId, watch } from 'vue';
import { VButton, VMessage } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { describeError, type AcpDetailContent } from '../../../entities/session';
import StoredAttachments from './StoredAttachments.vue';

const props = defineProps<{ seq: number; id: string; load: (seq: number, id: string) => Promise<AcpDetailContent>; requested?: boolean }>();
const emit = defineEmits<{ ready: [] }>();
const controls = useId();
const expanded = shallowRef(false);
const content = shallowRef<AcpDetailContent | null>(null);
const loading = shallowRef(false);
const error = shallowRef<string | null>(null);
let version = 0;

async function read() {
  if (loading.value || content.value !== null) return;
  const current = ++version;
  loading.value = true;
  error.value = null;
  try {
    const next = await props.load(props.seq, props.id);
    if (version === current) {
      content.value = next;
      emit('ready');
    }
  } catch (e) {
    if (version === current) error.value = describeError(e);
  } finally {
    if (version === current) loading.value = false;
  }
}

function toggle() {
  expanded.value = !expanded.value;
  if (expanded.value) void read();
}

watch(() => props.id, () => {
  version++;
  loading.value = false;
  content.value = null;
  error.value = null;
  if (expanded.value) void read();
});

watch(() => props.requested, (requested) => {
  if (requested) {
    expanded.value = true;
    void read();
  }
}, { immediate: true });
</script>

<template>
  <div class="history-detail">
    <VButton type="button" text severity="secondary" size="small" :aria-expanded="expanded" :aria-controls="controls" :label="t(expanded ? 'chat.history.hideFull' : 'chat.history.showFull')" data-testid="chat-full-detail" @click="toggle" />
    <div v-show="expanded" :id="controls" :aria-busy="loading">
      <span v-if="loading" role="status">{{ t('chat.history.loadingDetail') }}</span>
      <VMessage v-else-if="error" severity="error" size="small" role="alert">
        {{ error }}
        <VButton size="small" text :label="t('chat.state.retry')" @click="read" />
      </VMessage>
      <template v-else-if="content">
        <StoredAttachments v-if="content.attachments?.length" :attachments="content.attachments" />
        <pre class="full" data-testid="chat-full-detail-content">{{ content.text }}</pre>
      </template>
    </div>
    <slot v-if="!expanded || !content" name="preview" />
  </div>
</template>

<style scoped>
.history-detail {
  font-size: var(--vr-font-size-xs);
}
.full {
  margin: 0;
  padding: var(--vr-space-2);
  background: var(--vr-theme-code-bg, var(--vr-color-surface-muted));
  color: var(--vr-theme-code-text, var(--vr-color-text));
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
</style>
