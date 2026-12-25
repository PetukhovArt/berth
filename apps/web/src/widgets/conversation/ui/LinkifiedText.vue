<script setup lang="ts">
import { computed, shallowRef, watch } from 'vue';
import { cleanLinkText, openLink, type LinkTarget } from '../../../features/open-link';
import { LOCAL_LINK_FRAGMENT } from '../../../shared/lib/content/assets';
import { VMessage, vTooltip } from '../../../shared/ui/kit';
import { describeError } from '../../../entities/session';
import { linkifyText } from '../model/linkifyText';

const props = defineProps<{
  text: string;
  panelId?: string;
}>();

const segments = computed(() => linkifyText(props.text));
const openError = shallowRef('');

watch(() => props.text, () => {
  openError.value = '';
});

function hrefOf(target: LinkTarget): string {
  return target.kind === 'web'
    ? target.url
    : `${LOCAL_LINK_FRAGMENT}${encodeURIComponent(cleanLinkText(target))}`;
}

async function onOpen(target: LinkTarget): Promise<void> {
  openError.value = '';
  try {
    await openLink(target, { from: props.panelId });
  } catch (error) {
    openError.value = describeError(error);
  }
}
</script>

<template>
  <div class="linkified-root">
    <p class="linkified-body">
      <template v-for="(segment, index) in segments" :key="index">
        <template v-if="segment.kind === 'text'">{{ segment.text }}</template>
        <a
          v-else
          class="linkified-link"
          :href="hrefOf(segment.target)"
          v-tooltip="{ value: cleanLinkText(segment.target), showDelay: 600 }"
          :data-link-target="JSON.stringify(segment.target)"
          @click.prevent="onOpen(segment.target)"
        >{{ segment.text }}</a>
      </template>
    </p>
    <VMessage v-if="openError" class="linkified-error" severity="error" role="alert" data-testid="link-open-error">{{ openError }}</VMessage>
  </div>
</template>

<style scoped>
.linkified-root {
  min-width: 0;
}

.linkified-body {
  margin: 0;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.linkified-link {
  color: var(--rc-chat-link, color-mix(in srgb, var(--vr-palette-blue-500) 75%, var(--vr-color-text)));
  text-decoration: var(--rc-chat-link-decoration, none);
  text-decoration-color: color-mix(in srgb, currentColor 65%, transparent);
  text-underline-offset: 2px;
  cursor: pointer;
}

.linkified-link:hover,
.linkified-link:focus-visible {
  text-decoration: underline;
  text-underline-offset: 2px;
}

.linkified-link:focus-visible {
  border-radius: var(--vr-radius-sm);
  outline: 2px solid var(--vr-color-focus);
  outline-offset: 2px;
}

.linkified-error {
  margin-top: var(--vr-space-2);
  white-space: normal;
}
</style>
