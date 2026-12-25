<script setup lang="ts">
import { ref } from 'vue';
import { FileText, X } from '../../../shared/ui/icons';
import { VButton, VDialog, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';

const props = defineProps<{ index?: number; label: string; src?: string | null; removable?: boolean; optimized?: boolean; issue?: { state: 'preparing' } | { state: 'failed'; message: string; retryable: boolean } }>();
const emit = defineEmits<{ remove: []; retry: [] }>();
const previewOpen = ref(false);
const numberedLabel = () => (props.index !== undefined ? `#${props.index} · ${props.label}` : props.label);
</script>

<template>
  <span v-tooltip="numberedLabel()" class="chip" :data-issue="issue?.state" :data-testid="issue ? 'chat-attachment-issue' : 'chat-attachment'">
    <span v-if="index !== undefined && !issue" class="index" data-testid="chat-attachment-index">#{{ index }}</span>
    <span v-if="issue" class="issue-text">{{ issue.state === 'failed' ? issue.message : label }}</span>
    <VButton v-else-if="src" text severity="secondary" class="preview-trigger" aria-haspopup="dialog" data-testid="chat-attachment-preview-open" @click="previewOpen = true">
      <img class="thumb" :src="src" alt="" />
      <span class="label vr-truncate">{{ label }}</span>
    </VButton>
    <template v-else>
      <FileText :size="14" class="icon" />
      <span class="label vr-truncate">{{ label }}</span>
    </template>
    <VButton v-if="issue?.state === 'failed' && issue.retryable" :label="t('chat.attach.retry')" severity="secondary" text size="small" data-testid="chat-attachment-retry" @click="emit('retry')" />
    <span v-if="optimized" class="optimized" data-testid="chat-attachment-optimized">{{ t('chat.attach.optimized') }}</span>
    <VIconButton v-if="removable" class="remove" :label="t('chat.attach.remove', { name: numberedLabel() })" data-testid="chat-attachment-remove" @click="emit('remove')">
      <template #icon><X :size="12" /></template>
    </VIconButton>
  </span>
  <VDialog v-if="src" v-model:visible="previewOpen" modal dismissable-mask :header="numberedLabel()" :draggable="false" :style="{ maxWidth: '94vw' }" data-testid="chat-attachment-preview">
    <img class="preview-image" :src="src" :alt="numberedLabel()" />
  </VDialog>
</template>

<style scoped>
.chip {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  max-width: 220px;
  height: 28px;
  padding: 0 var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  background: var(--vr-color-surface-muted);
  border-radius: var(--vr-radius-sm);
}

.thumb {
  flex: none;
  width: 20px;
  height: 20px;
  object-fit: cover;
  border-radius: var(--vr-radius-chip);
}

.index {
  flex: none;
  font-size: var(--vr-font-size-2xs);
  font-weight: 600;
  font-variant-numeric: tabular-nums;
  color: var(--vr-color-text-muted);
}

.preview-trigger {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  padding: 0;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  cursor: zoom-in;
}

.preview-image {
  display: block;
  max-width: 88vw;
  max-height: 80vh;
  object-fit: contain;
}

.icon {
  flex: none;
  color: var(--vr-color-text-muted);
}

.chip[data-issue] {
  flex: 1 1 100%;
  max-width: 100%;
  height: auto;
  min-height: 28px;
}
.chip[data-issue='failed'] { color: var(--vr-color-danger); }
.issue-text { flex: 1; min-width: 0; overflow-wrap: anywhere; }
.optimized { flex: none; font-size: var(--vr-font-size-2xs); color: var(--vr-color-text-muted); }

.remove {
  flex: none;
  width: 24px;
  height: 24px;
}

:root[data-vr-viewport='phone'] .chip:has(button),
:root[data-vr-viewport='phone'] .chip > .p-button {
  min-height: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .chip > .remove {
  min-width: var(--vr-size-touch);
}
</style>
