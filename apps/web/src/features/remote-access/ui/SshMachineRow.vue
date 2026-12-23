<script setup lang="ts">
import SettingLabel from '../../../shared/ui/SettingLabel.vue';
import { computed, onMounted, shallowRef, watch } from 'vue';
import { RotateCw } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage } from '../../../shared/ui/kit';
import { invoke } from '../../../bridge';
import { settleAll } from '../../../entities/document';
import { describeError } from '../../../shared/api/connectors/api';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { SETTINGS } from '../../../shared/config/settings/schema';
import { useScope } from '../../../shared/lib/scope';

type TargetSource = 'env' | 'setting';
type StartedTarget = {
  target: { destination: string; source: TargetSource } | null;
  refused: { value: string; source: TargetSource } | null;
};

const KEY = 'remote.ssh';
const INPUT_ID = 'setting-remote.ssh';

const { t } = useI18n();
const { values, set } = useSettings();
const scope = useScope();
const started = shallowRef<StartedTarget | null>(null);
const failure = shallowRef<string | null>(null);
const restarting = shallowRef(false);
const saved = computed(() => values.value[KEY].trim());
const draft = shallowRef(saved.value);
const draftRefused = shallowRef(false);

watch(saved, (next) => {
  draft.value = next;
  draftRefused.value = false;
});

const startedBy = (source: TargetSource) => {
  const value = started.value;
  if (value?.target?.source === source) return value.target.destination;
  if (value?.refused?.source === source) return value.refused.value;
  return null;
};
const envValue = computed(() => startedBy('env'));
const refused = computed(() => draftRefused.value || saved.value.startsWith('-'));
const pending = computed(() => started.value !== null && envValue.value === null && !refused.value && saved.value !== (startedBy('setting') ?? ''));

onMounted(async () => {
  try {
    started.value = await scope.load(invoke<StartedTarget>('remote_ssh_started'));
  } catch (e) {
    failure.value = describeError(e);
  }
});

function commit() {
  const next = draft.value.trim();
  draftRefused.value = next.startsWith('-');
  if (draftRefused.value) return;
  set(KEY, next);
}

async function restart() {
  restarting.value = true;
  try {
    if (!(await settleAll())) return;
    await invoke('app_restart');
  } catch (e) {
    failure.value = describeError(e);
  } finally {
    restarting.value = false;
  }
}
</script>

<template>
  <div class="row vr-field" data-testid="setting-row-remote.ssh">
    <div class="meta">
      <SettingLabel :label="t('remote.def.ssh.label')" :details="t('remote.def.ssh.description')" :field-id="INPUT_ID" :setting-key="KEY" :scope="SETTINGS[KEY].scope" :restart="SETTINGS[KEY].restart" />
    </div>
    <div class="control">
      <VInputText v-model="draft" class="input" :invalid="refused" :placeholder="t('remote.def.ssh.placeholder')" :id="INPUT_ID" :data-testid="INPUT_ID" @change="commit" />
    </div>
    <VMessage v-if="refused" severity="error" data-testid="remote-ssh-refused">{{ t('remote.def.ssh.refused') }}</VMessage>
    <VMessage v-else-if="envValue !== null" severity="warn" data-testid="remote-ssh-overridden">{{ t('remote.def.ssh.overridden', { value: envValue }) }}</VMessage>
    <VMessage v-else-if="pending" severity="info" data-testid="remote-ssh-pending">
      <span class="pending">
        {{ t('remote.def.ssh.pending') }}
        <VButton size="small" severity="secondary" :label="t('remote.def.ssh.restart')" :loading="restarting" data-testid="remote-ssh-restart" @click="restart">
          <template #icon><RotateCw :size="14" /></template>
        </VButton>
      </span>
    </VMessage>
    <VMessage v-if="failure" severity="error" data-testid="remote-ssh-error">{{ failure }}</VMessage>
  </div>
</template>

<style scoped>
.row {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-2) 0;
  border-bottom: 1px solid var(--vr-color-border);
}

.row.vr-field > * {
  flex: none;
}

.meta {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  min-width: 0;
}

.label {
  font-weight: 600;
}

.description {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.key {
  align-self: flex-start;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  color: var(--vr-color-text-muted);
}

.control {
  display: flex;
  align-items: center;
  min-width: 0;
}

.input {
  flex: 1;
  min-width: 0;
  font-family: var(--vr-font-mono);
}

.pending {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}
</style>
