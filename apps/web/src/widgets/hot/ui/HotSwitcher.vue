<script setup lang="ts">
import { computed, nextTick, useTemplateRef, watch } from 'vue';
import { ChevronRight, SquareTerminal } from '../../../shared/ui/icons';
import { HarnessIcon, StatusIcon } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import PalettePanel from '../../../shared/ui/PalettePanel.vue';
import { useHot } from '../model/hot';
import { chooseSwitcher, switcher } from '../model/hotkeys';

const hot = useHot();
const list = useTemplateRef<HTMLElement>('list');

const rows = computed(() => {
  const byKey = new Map(hot.items.value.map((item) => [item.key, item]));
  return (switcher.value?.keys ?? []).flatMap((key) => {
    const item = byKey.get(key);
    return item ? [item] : [];
  });
});

watch(
  () => switcher.value?.index,
  async () => {
    await nextTick();
    list.value?.querySelector('[data-current="true"]')?.scrollIntoView({ block: 'nearest' });
  },
);
</script>

<template>
  <PalettePanel :label="t('hot.switcher.dialog')" testid="hot-switcher" @close="switcher = null">
      <ul ref="list" class="results vr-sheet-body" role="listbox">
        <li
          v-for="(item, position) in rows"
          :key="item.key"
          class="item"
          role="option"
          :aria-selected="position === switcher?.index"
          :data-current="position === switcher?.index"
          :data-status="item.label"
          data-testid="hot-switcher-item"
          :data-key="item.key"
          @pointermove="switcher && (switcher = { keys: switcher.keys, index: position })"
          @click="chooseSwitcher(position)"
        >
          <StatusIcon :status="item.status" :unseen="item.unseen" />
          <SquareTerminal v-if="!item.kind" :size="12" class="shell" />
          <HarnessIcon v-else :harness="item.kind" />
          <span class="text">
            <span class="head">
              <span class="title">{{ item.title }}</span>
              <span v-if="item.project || item.branch" class="crumb">
                <template v-if="item.project">{{ item.project }}</template>
                <ChevronRight v-if="item.project && item.branch" :size="12" />
                <span v-if="item.branch" class="branch">{{ item.branch }}</span>
              </span>
            </span>
            <span v-if="item.preview" class="preview vr-truncate">{{ item.preview }}</span>
          </span>
        </li>
        <li v-if="!rows.length" class="none">{{ t('hot.switcher.empty') }}</li>
      </ul>
  </PalettePanel>
</template>

<style scoped>
.results {
  max-height: 60vh;
}

.item {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-height: var(--vr-size-row);
  padding: var(--vr-space-1) var(--vr-space-3);
  color: var(--vr-color-text-muted);
  border-radius: var(--vr-radius-md);
}

.item[data-current='true'] {
  background: var(--vr-color-nav-active);
}

.shell {
  flex: none;
}

.text {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-width: 0;
}

.head {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  white-space: nowrap;
}

.title {
  min-width: 0;
  overflow: hidden;
  font-weight: 600;
  color: var(--vr-color-text);
  text-overflow: ellipsis;
}

.crumb {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  min-width: 0;
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
  text-overflow: ellipsis;
}

.branch {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
}

.preview {
  font-size: var(--vr-font-size-xs);
}

.none {
  padding: var(--vr-space-3);
  color: var(--vr-color-text-muted);
}
</style>
