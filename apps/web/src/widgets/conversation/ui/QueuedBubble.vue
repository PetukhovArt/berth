<script setup lang="ts">
import { nextTick, shallowRef, useTemplateRef } from 'vue';
import { VButton, VTextarea } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { stripSpeechFillers } from '../../../shared/lib/speechFillers';
import type { AcpQueuedPrompt } from '../../../entities/session';
import StoredAttachments from './StoredAttachments.vue';
import LinkifiedText from './LinkifiedText.vue';

const props = defineProps<{ item: AcpQueuedPrompt; agentLabel: string; canSendNow?: boolean; panelId?: string }>();
const emit = defineEmits<{ edit: [id: number, text: string]; remove: [id: number]; sendNow: [id: number] }>();

const editing = defineModel<boolean>('editing', { default: false });
const draft = shallowRef('');
const input = useTemplateRef<{ $el: HTMLTextAreaElement }>('input');

async function startEdit() {
  draft.value = props.item.prompt.text;
  editing.value = true;
  await nextTick();
  input.value?.$el.focus();
}

function save() {
  const text = stripSpeechFillers(draft.value).trim();
  if (text && text !== props.item.prompt.text) emit('edit', props.item.id, text);
  editing.value = false;
}

function onKey(event: KeyboardEvent) {
  if (event.isComposing) return;
  if (event.key === 'Escape') {
    event.stopPropagation();
    editing.value = false;
  } else if (event.key === 'Enter' && !event.shiftKey) {
    event.preventDefault();
    save();
  }
}
</script>

<template>
  <div class="queued" data-testid="queue-item">
    <StoredAttachments v-if="item.prompt.attachments.length" :attachments="item.prompt.attachments" />
    <div class="bubble">
      <VTextarea v-if="editing" ref="input" v-model="draft" class="edit" rows="2" :aria-label="t('chat.queued.editLabel')" data-testid="queue-item-input" @keydown="onKey" />
      <LinkifiedText v-else class="text" :text="item.prompt.text" :panel-id="panelId" data-testid="queue-item-text" />
    </div>
    <p class="hint">{{ t('chat.queued.text', { agent: agentLabel }) }}</p>
    <div class="actions">
      <template v-if="editing">
        <VButton :label="t('chat.queued.save')" link size="small" data-testid="queue-save" @click="save" />
        <VButton :label="t('chat.queued.cancel')" link size="small" data-testid="queue-cancel" @click="editing = false" />
      </template>
      <VButton v-else :label="t('chat.queued.edit')" link size="small" data-testid="queue-edit" @click="startEdit" />
      <VButton v-if="canSendNow && !editing" :label="t('chat.queued.sendNow')" link size="small" data-testid="queue-send-now" @click="emit('sendNow', item.id)" />
      <VButton :label="t('chat.queued.remove')" link size="small" data-testid="queue-remove" @click="emit('remove', item.id)" />
    </div>
  </div>
</template>

<style scoped>
.queued {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  align-items: flex-end;
  max-width: 100%;
}

.bubble {
  box-sizing: border-box;
  min-width: 0;
  max-width: 100%;
  padding: 9px 14px;
  border: 1px dashed var(--vr-color-border-strong);
  border-radius: var(--vr-radius-bubble) var(--vr-radius-bubble) var(--vr-radius-chip) var(--vr-radius-bubble);
}

.bubble:focus-within {
  border-color: var(--vr-color-focus);
  outline: 2px solid var(--vr-color-focus);
  outline-offset: -1px;
}

.text {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  line-height: 1.57;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.edit {
  display: block;
  width: 100%;
  min-width: 240px;
  padding: 0;
  font: inherit;
  font-size: var(--vr-font-size-sm);
  line-height: 1.57;
  color: var(--vr-color-text);
  resize: none;
  background: none;
  border: 0;
  border-radius: 0;
  box-shadow: none;
  outline: none;
  field-sizing: content;
}

.hint {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-theme-subtle-text, var(--vr-color-text-subtle));
}

.actions {
  display: flex;
  gap: var(--vr-space-3);
}
</style>
