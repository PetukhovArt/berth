<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { Plus, Save, Trash2 } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage } from '../../../shared/ui/kit';
import { isDesktop } from '../../../bridge';
import { describeError } from '../../../shared/api/connectors/api';
import { useSettings } from '../../../shared/config/settings/store';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useDock } from '../../../shared/model/dock';
import { readSharedDictionary, writeSharedDictionary, type DictionaryEntry } from '../../../shared/lib/nativeVoice';
import { repoDirOf } from '../model/voiceInput';

const { t } = useI18n();
const { values, set } = useSettings();
const { activeKey } = useDock();

const newPersonalTerm = shallowRef('');
const newPersonalAliases = shallowRef('');

const sharedEntries = shallowRef<DictionaryEntry[]>([]);
const sharedPath = shallowRef('');
const sharedError = shallowRef<string | null>(null);
const sharedLoadFailed = shallowRef(false);
const sharedSaving = shallowRef(false);
const newSharedTerm = shallowRef('');
const newSharedAliases = shallowRef('');

const personalRows = computed(() =>
  Object.entries(values.value['voice.dictionary']).map(([term, aliases]) => ({ term, aliases })),
);

const activeRepoDir = computed(() => repoDirOf(activeKey.value) ?? null);

watch(
  activeRepoDir,
  async (dir) => {
    sharedError.value = null;
    sharedLoadFailed.value = false;
    if (!isDesktop || !dir) {
      sharedEntries.value = [];
      sharedPath.value = '';
      return;
    }
    try {
      const result = await readSharedDictionary(dir);
      sharedPath.value = result.path;
      sharedEntries.value = result.entries;
      sharedError.value = result.error;
      sharedLoadFailed.value = Boolean(result.error);
    } catch (e) {
      sharedError.value = describeError(e);
      sharedLoadFailed.value = true;
    }
  },
  { immediate: true },
);

function addPersonal() {
  const term = newPersonalTerm.value.trim();
  if (!term) return;
  const next = { ...values.value['voice.dictionary'], [term]: newPersonalAliases.value.trim() };
  set('voice.dictionary', next);
  newPersonalTerm.value = '';
  newPersonalAliases.value = '';
}

function removePersonal(term: string) {
  const next = { ...values.value['voice.dictionary'] };
  delete next[term];
  set('voice.dictionary', next);
}

function addShared() {
  const term = newSharedTerm.value.trim();
  if (!term) return;
  const aliases = newSharedAliases.value
    .split(',')
    .map((a) => a.trim())
    .filter(Boolean);
  sharedEntries.value = [...sharedEntries.value.filter((item) => item.term.toLowerCase() !== term.toLowerCase()), { term, aliases }];
  newSharedTerm.value = '';
  newSharedAliases.value = '';
}

function removeShared(term: string) {
  sharedEntries.value = sharedEntries.value.filter((item) => item.term !== term);
}

async function saveShared() {
  if (!isDesktop || !activeRepoDir.value || sharedLoadFailed.value) return;
  sharedSaving.value = true;
  sharedError.value = null;
  try {
    await writeSharedDictionary(activeRepoDir.value, sharedEntries.value);
  } catch (e) {
    sharedError.value = describeError(e);
  } finally {
    sharedSaving.value = false;
  }
}
</script>

<template>
  <div class="dictionaries" data-testid="voice-dictionaries">
    <div class="block" data-testid="voice-personal-dictionary">
      <h3>{{ t('voice.dictionary.personalTitle') }}</h3>
      <p class="hint">{{ t('voice.dictionary.personalHint') }}</p>
      <div class="add-row">
        <VInputText v-model="newPersonalTerm" class="term-input" :placeholder="t('voice.dictionary.termPlaceholder')" data-testid="voice-personal-term" @keydown.enter="addPersonal" />
        <VInputText v-model="newPersonalAliases" class="aliases-input" :placeholder="t('voice.dictionary.aliasesPlaceholder')" data-testid="voice-personal-aliases" @keydown.enter="addPersonal" />
        <VButton size="small" severity="secondary" :label="t('voice.dictionary.add')" :disabled="!newPersonalTerm.trim()" data-testid="voice-personal-add" @click="addPersonal">
          <template #icon><Plus :size="14" /></template>
        </VButton>
      </div>
      <div v-if="personalRows.length" class="entries">
        <div v-for="row in personalRows" :key="row.term" class="entry">
          <span class="entry-term">{{ row.term }}</span>
          <span class="entry-aliases">{{ row.aliases }}</span>
          <VButton class="entry-remove" size="small" severity="secondary" text :aria-label="t('voice.dictionary.remove')" @click="removePersonal(row.term)">
            <template #icon><Trash2 :size="14" /></template>
          </VButton>
        </div>
      </div>
      <p v-else class="hint">{{ t('voice.dictionary.empty') }}</p>
    </div>

    <div v-if="isDesktop" class="block" data-testid="voice-shared-dictionary">
      <h3>{{ t('voice.dictionary.sharedTitle') }}</h3>
      <template v-if="activeRepoDir">
        <p class="hint">{{ t('voice.dictionary.sharedHint', { path: sharedPath }) }}</p>
        <VMessage v-if="sharedError" severity="warn" size="small">{{ sharedError }}</VMessage>
        <div class="add-row">
          <VInputText v-model="newSharedTerm" class="term-input" :placeholder="t('voice.dictionary.termPlaceholder')" data-testid="voice-shared-term" @keydown.enter="addShared" />
          <VInputText v-model="newSharedAliases" class="aliases-input" :placeholder="t('voice.dictionary.aliasesPlaceholder')" data-testid="voice-shared-aliases" @keydown.enter="addShared" />
          <VButton size="small" severity="secondary" :label="t('voice.dictionary.add')" :disabled="sharedLoadFailed || !newSharedTerm.trim()" data-testid="voice-shared-add" @click="addShared">
            <template #icon><Plus :size="14" /></template>
          </VButton>
        </div>
        <div v-if="sharedEntries.length" class="entries">
          <div v-for="entry in sharedEntries" :key="entry.term" class="entry">
            <span class="entry-term">{{ entry.term }}</span>
            <span class="entry-aliases">{{ entry.aliases.join(', ') }}</span>
            <VButton class="entry-remove" size="small" severity="secondary" text :aria-label="t('voice.dictionary.remove')" @click="removeShared(entry.term)">
              <template #icon><Trash2 :size="14" /></template>
            </VButton>
          </div>
        </div>
        <p v-else class="hint">{{ t('voice.dictionary.empty') }}</p>
        <div class="actions">
          <VButton size="small" severity="secondary" :label="t('voice.dictionary.saveShared')" :disabled="sharedSaving || sharedLoadFailed" data-testid="voice-shared-save" @click="saveShared">
            <template #icon><Save :size="14" /></template>
          </VButton>
        </div>
      </template>
      <p v-else class="hint">{{ t('voice.dictionary.noRepo') }}</p>
    </div>
  </div>
</template>

<style scoped>
.dictionaries {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-4);
}

.block {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.block h3 {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.hint {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.add-row {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.term-input {
  flex: 1 1 160px;
}

.aliases-input {
  flex: 2 1 240px;
}

.entries {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
}

.entry {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-1) var(--vr-space-2);
  background: var(--vr-color-surface-sunken);
  border-radius: var(--vr-radius-sm);
}

.entry-term {
  min-width: 0;
  font-weight: 600;
  overflow-wrap: anywhere;
}

.entry-aliases {
  flex: 1;
  min-width: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.entry-remove {
  flex: none;
}

.actions {
  display: flex;
  justify-content: flex-start;
}
</style>
