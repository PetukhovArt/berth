<script setup lang="ts">
import { ref } from 'vue';
import { FileText, X } from '../../../shared/ui/icons';
import { VButton, VDialog, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';

defineProps<{ label: string; src?: string | null; removable?: boolean }>();
const emit = defineEmits<{ remove: [] }>();
const previewOpen = ref(false);
</script>

<template>
  <span v-tooltip="label" class="chip" data-testid="chat-attachment">
    <VButton v-if="src" text severity="secondary" class="preview-trigger" aria-haspopup="dialog" data-testid="chat-attachment-preview-open" @click="previewOpen = true">
      <img class="thumb" :src="src" alt="" />
      <span class="label vr-truncate">{{ label }}</span>
    </VButton>
    <template v-else>
      <FileText :size="14" class="icon" />
      <span class="label vr-truncate">{{ label }}</span>
    </template>
    <VIconButton v-if="removable" class="remove" :label="t('chat.attach.remove', { name: label })" data-testid="chat-attachment-remove" @click="emit('remove')">
      <template #icon><X :size="12" /></template>
    </VIconButton>
  </span>
  <VDialog v-if="src" v-model:visible="previewOpen" modal dismissable-mask :header="label" :draggable="false" :style="{ maxWidth: '94vw' }" data-testid="chat-attachment-preview">
    <img class="preview-image" :src="src" :alt="label" />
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

.remove {
  flex: none;
  width: 16px;
  height: 16px;
}

:root[data-vr-viewport='phone'] .chip:has(button),
:root[data-vr-viewport='phone'] .chip > .p-button {
  min-height: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .chip > .remove {
  min-width: var(--vr-size-touch);
}
</style>
