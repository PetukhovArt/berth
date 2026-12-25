<script setup lang="ts">
import { computed, ref, useTemplateRef, watch } from 'vue';
import { FileText } from '../../../shared/ui/icons';
import { VButton, VMessage, VTextarea, useIsPhone } from '../../../shared/ui/kit';
import SheetPopover from '../../../shared/ui/SheetPopover.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { toggleAt, type MenuAction } from '../../../shared/lib/menuAction';
import { describeError, saveTaskNote, useTaskNote } from '../../../entities/session';
import DialogActions from '../../../shared/ui/DialogActions.vue';

const props = defineProps<{ worktreeId: string; branch: string }>();

const phone = useIsPhone();
const note = useTaskNote(() => props.worktreeId);
const popover = useTemplateRef<InstanceType<typeof SheetPopover>>('popover');
const draft = ref('');
const busy = ref(false);
const error = ref<string | null>(null);

function opened() {
  draft.value = note.value;
  error.value = null;
}

async function save(text: string) {
  if (busy.value) return;
  busy.value = true;
  error.value = null;
  try {
    await saveTaskNote(props.worktreeId, text);
    popover.value?.hide();
  } catch (failure) {
    error.value = describeError(failure);
  } finally {
    busy.value = false;
  }
}

const item = computed<MenuAction>(() => ({ label: t('taskNote.open'), hint: note.value || undefined, icon: FileText, testid: 'session-menu-task-note', run: (target) => toggleAt(popover.value, target) }));
defineExpose({ item });

watch(
  () => props.worktreeId,
  () => popover.value?.hide(),
);
</script>

<template>
  <SheetPopover ref="popover" :label="t('taskNote.title', { branch })" :title="t('taskNote.title', { branch })" @show="opened">
    <form class="form" data-testid="task-note-form" @submit.prevent="save(draft)">
      <span v-if="!phone" class="heading">{{ t('taskNote.title', { branch }) }}</span>
      <VTextarea v-model="draft" rows="5" auto-resize :placeholder="t('taskNote.placeholder')" data-testid="task-note-text" autofocus />
      <span class="hint">{{ t('taskNote.hint') }}</span>
      <VMessage v-if="error" severity="error" data-testid="task-note-error">{{ error }}</VMessage>
      <DialogActions :cancel-label="t('taskNote.cancel')" :confirm-label="t('taskNote.save')" submit focus="none" :busy="busy" confirm-testid="task-note-save" @cancel="popover?.hide()">
        <template #start="{ size }"><VButton :label="t('taskNote.clear')" text severity="secondary" :size="size" :disabled="busy || !note" data-testid="task-note-clear" @click="save('')" /></template>
      </DialogActions>
    </form>
  </SheetPopover>
</template>

<style scoped>
.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  width: min(340px, 80vw);
}

.heading {
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.hint {
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-xs);
}

</style>
