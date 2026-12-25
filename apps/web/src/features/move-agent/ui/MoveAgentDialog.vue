<script setup lang="ts">
import { computed, shallowRef } from 'vue';
import { Check } from '../../../shared/ui/icons';
import { VButton, VDialog, VMessage, VRowButton, VSelect, useIsPhone } from '../../../shared/ui/kit';
import DialogActions from '../../../shared/ui/DialogActions.vue';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { useBerth, useAction, moveAgent, useWorktreeOptions } from '../../../entities/session';

const props = defineProps<{ agent: string }>();
const emit = defineEmits<{ moved: []; close: [] }>();

const berth = useBerth();
const phone = useIsPhone();
const selectPt = { label: { autofocus: true } };
const current = computed(() => berth?.entities.value.agents.get(props.agent)?.worktree_id);
const project = computed(() => (current.value ? berth?.entities.value.worktrees.get(current.value)?.project_id : undefined));
const options = useWorktreeOptions(() => project.value, () => current.value);

const picked = shallowRef<string | null>(null);
const { busy, error, run } = useAction();

const target = computed(() => options.value.find((option) => option.id === picked.value)?.id ?? options.value[0]?.id);

function pick(worktree: unknown) {
  if (typeof worktree === 'string') picked.value = worktree;
}

async function submit() {
  const worktree = target.value;
  if (!worktree) return;
  if (await run(() => moveAgent(props.agent, worktree))) emit('moved');
}
</script>

<template>
  <PhoneSheet v-if="berth && phone" :model-value="true" :label="t('agents.move.title')" :title="t('agents.move.title')" close-testid="move-agent-close" data-testid="move-agent-dialog" @update:model-value="!$event && emit('close')">
    <template v-if="!options.length">
      <p class="state" role="status">{{ t('agents.move.none') }}</p>
      <VButton :label="t('common.cancel')" severity="secondary" class="sheet-cancel" @click="emit('close')" />
    </template>
    <form v-else class="form sheet-form" @submit.prevent="submit">
      <div class="worktree-list" role="listbox" :aria-label="t('agents.move.target')" data-testid="move-agent-worktree">
        <VRowButton
          v-for="option in options"
          :key="option.id"
          class="worktree-option"
          :active="option.id === target"
          role="option"
          :aria-selected="option.id === target"
          @click="pick(option.id)"
        >
          <span class="worktree-label">{{ option.label }}</span>
          <template #trailing>
            <Check v-if="option.id === target" :size="16" aria-hidden="true" />
          </template>
        </VRowButton>
      </div>
      <VMessage v-if="error" severity="error" data-testid="move-agent-error">{{ error }}</VMessage>
      <div class="sheet-actions">
        <VButton type="button" :label="t('common.cancel')" severity="secondary" :disabled="busy" @click="emit('close')" />
        <VButton type="submit" :label="t('agents.move.submit')" :loading="busy" :disabled="!target" data-testid="move-agent-submit" />
      </div>
    </form>
  </PhoneSheet>
  <VDialog v-else-if="berth" :visible="true" modal :header="t('agents.move.title')" :style="{ width: '28rem', maxWidth: '95vw' }" data-testid="move-agent-dialog" @update:visible="emit('close')">
    <p v-if="!options.length" class="state" role="status">{{ t('agents.move.none') }}</p>
    <form v-else class="form" @submit.prevent="submit">
      <VSelect
        :model-value="target"
        :options="options"
        option-label="label"
        option-value="id"
        :aria-label="t('agents.move.target')"
        :pt="selectPt"
        data-testid="move-agent-worktree"
        @update:model-value="pick"
      />
      <VMessage v-if="error" severity="error" data-testid="move-agent-error">{{ error }}</VMessage>
      <DialogActions submit :confirm-label="t('agents.move.submit')" :busy="busy" :disabled="!target" focus="none" confirm-testid="move-agent-submit" @cancel="emit('close')" />
    </form>
    <DialogActions v-if="!options.length" class="actions" @cancel="emit('close')" />
  </VDialog>
</template>

<style scoped>
.state {
  margin: 0;
  color: var(--vr-color-text-muted);
}

.form {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.actions {
  margin-top: var(--vr-space-3);
}

.sheet-form {
  padding-top: var(--vr-space-2);
}

.worktree-list {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  max-height: 44dvh;
  overflow-y: auto;
}

.worktree-option {
  border-radius: var(--vr-radius-lg);
}

.worktree-label {
  white-space: normal;
  overflow-wrap: anywhere;
}

.sheet-actions {
  display: flex;
  gap: var(--vr-space-2);
}

.sheet-actions > :deep(*) {
  flex: 1 1 0;
  min-inline-size: 0;
}

.sheet-cancel {
  width: 100%;
  margin-top: var(--vr-space-3);
}
</style>
