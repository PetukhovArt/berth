<script setup lang="ts">
import { computed, onBeforeUnmount, shallowRef, useTemplateRef, watch, type Component } from 'vue';
import { Copy, ExternalLink, FileCode, FileText, Pencil } from '../../../shared/ui/icons';
import { VContextMenu, VRowButton, useIsPhone } from '../../../shared/ui/kit';
import PhoneSheet from '../../../shared/ui/PhoneSheet.vue';
import { copyText } from '../../../shared/lib/atlassian';
import { t } from '../../../shared/lib/i18n/i18n';
import { describeError } from '../../../entities/session';
import { linkActionKeys, type LinkActionKey } from '../model/linkActions';
import { linkAt, selectedLocalLink } from '../model/linkAt';
import type { LinkOps, MenuLink } from '../model/types';

const NOTICE_MS = 1600;

const props = defineProps<{ root: HTMLElement | null; ops: LinkOps }>();

const phone = useIsPhone();
const menu = useTemplateRef<InstanceType<typeof VContextMenu>>('menu');
const target = shallowRef<MenuLink | null>(null);
const sheetOpen = shallowRef(false);
const notice = shallowRef<{ text: string; error: boolean } | null>(null);
let noticeTimer = 0;

const GLYPHS: Record<LinkActionKey, Component> = { copy: Copy, berth: FileText, browser: ExternalLink, editor: Pencil, system: FileCode };

type Item = { key: LinkActionKey; label: string; glyph: Component; command: () => void };

const items = computed<Item[]>(() => {
  const link = target.value;
  if (!link) return [];
  return linkActionKeys(link).map((key) => ({ key, label: t(`chat.linkMenu.${key}`), glyph: GLYPHS[key], command: () => void run(key, link) }));
});
const title = computed(() => (target.value ? props.ops.text(target.value) : ''));

function show(text: string, error = false) {
  notice.value = { text, error };
  window.clearTimeout(noticeTimer);
  noticeTimer = window.setTimeout(() => (notice.value = null), NOTICE_MS);
}

async function run(key: LinkActionKey, link: MenuLink) {
  sheetOpen.value = false;
  try {
    if (key === 'copy') {
      await copyText(props.ops.text(link));
      show(t('chat.linkMenu.copied'));
    } else {
      await props.ops.open(link, key === 'berth' ? 'berth' : 'system');
    }
  } catch (error) {
    show(key === 'copy' ? t('chat.linkMenu.copyFailed') : describeError(error), true);
  }
}

function onContextMenu(event: MouseEvent) {
  const root = props.root;
  const link = root && linkAt(event.target, root, props.ops.parse);
  if (!link) return;
  event.preventDefault();
  target.value = link;
  if (phone.value) sheetOpen.value = true;
  else menu.value?.show(event);
}

function onCopy(event: ClipboardEvent) {
  const root = props.root;
  const link = root && selectedLocalLink(document.getSelection(), root, props.ops.parse);
  if (!link || !event.clipboardData) return;
  event.clipboardData.setData('text/plain', props.ops.text(link));
  event.preventDefault();
}

watch(
  () => props.root,
  (root, _previous, onCleanup) => {
    if (!root) return;
    root.addEventListener('contextmenu', onContextMenu);
    root.addEventListener('copy', onCopy);
    onCleanup(() => {
      root.removeEventListener('contextmenu', onContextMenu);
      root.removeEventListener('copy', onCopy);
    });
  },
  { immediate: true },
);
onBeforeUnmount(() => window.clearTimeout(noticeTimer));
</script>

<template>
  <PhoneSheet v-if="phone" v-model="sheetOpen" :label="t('chat.linkMenu.label')" :title="title" close-testid="link-menu-close" data-testid="link-menu-sheet">
    <div class="sheet-items">
      <VRowButton v-for="item in items" :key="item.key" class="sheet-item" :data-testid="`link-menu-${item.key}`" @click="item.command">
        <template #leading><component :is="item.glyph" class="sheet-icon" :size="18" aria-hidden="true" /></template>
        <span class="sheet-label">{{ item.label }}</span>
      </VRowButton>
    </div>
  </PhoneSheet>
  <VContextMenu v-else ref="menu" :model="items">
    <template #item="{ item, props: itemProps }">
      <a v-bind="itemProps.action" :data-testid="`link-menu-${item.key}`">{{ item.label }}</a>
    </template>
  </VContextMenu>
  <output v-if="notice" class="link-notice" :data-error="notice.error || undefined" :role="notice.error ? 'alert' : 'status'" data-testid="link-menu-notice">{{ notice.text }}</output>
</template>

<style scoped>
.sheet-items {
  display: flex;
  flex-direction: column;
  padding-block: var(--vr-space-2);
}

.sheet-item {
  gap: var(--vr-space-3);
  inline-size: 100%;
  min-block-size: var(--vr-size-control);
  padding: var(--vr-space-2) var(--vr-space-3);
  border-radius: var(--vr-radius-lg);
  color: var(--vr-color-text);
  font-weight: 500;
}

.sheet-item:is(:hover, :active, :focus-visible):not(:disabled) {
  background: color-mix(in srgb, var(--vr-color-text) 8%, transparent);
}

.sheet-icon {
  flex: none;
  color: var(--vr-color-text-muted);
}

.sheet-label {
  white-space: normal;
  overflow-wrap: anywhere;
}

.link-notice {
  position: fixed;
  inset-inline: var(--vr-space-3);
  inset-block-end: calc(var(--vr-space-6) + var(--vr-safe-bottom));
  z-index: var(--vr-z-overlay);
  inline-size: max-content;
  max-inline-size: calc(100% - 2 * var(--vr-space-3));
  margin-inline: auto;
  padding: var(--vr-space-2) var(--vr-space-4);
  border-radius: var(--vr-radius-lg);
  background: var(--vr-color-surface-raised);
  box-shadow: var(--vr-shadow-popover);
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-sm);
  overflow-wrap: anywhere;
  pointer-events: none;
}

.link-notice[data-error] {
  color: var(--vr-color-danger);
}
</style>
