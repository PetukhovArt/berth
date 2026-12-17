<script setup lang="ts">
import { computed } from 'vue';
import { profileFamily } from '../api/providers';
import { t } from '../lib/i18n/i18n';
import antigravity from './assets/agents/antigravity.svg';
import claude from './assets/agents/claude.svg';
import codex from './assets/agents/codex.png';
import grok from './assets/agents/grok.png';

const props = withDefaults(defineProps<{ harness: string; size?: number }>(), { size: 12 });
const BRAND = { antigravity, claude, codex, grok };
type BrandedAgent = keyof typeof BRAND;
const normalized = computed(() => {
  const key = props.harness.toLowerCase().replace(/^acp:/, '');
  return key === 'grok_build' ? 'grok' : key === 'agy' ? 'antigravity' : profileFamily(key) ?? key;
});
const isBranded = (key: string): key is BrandedAgent => Object.hasOwn(BRAND, key);
const brand = computed(() => isBranded(normalized.value) ? BRAND[normalized.value] : undefined);
const label = computed(() => {
  const key = normalized.value;
  if (isBranded(key)) return t(`workbench.external.harness.${key}`);
  if (key === 'acp') return 'ACP';
  if (key === 'opencode') return 'OpenCode';
  return key.charAt(0).toUpperCase() + key.slice(1);
});
</script>

<template>
  <img v-if="brand" class="harness" :data-harness="normalized" :src="brand" :width="size" :height="size" :alt="label" draggable="false" />
  <svg v-else class="harness" :data-harness="normalized" :width="size" :height="size" viewBox="0 0 24 24" role="img" :aria-label="label">
    <title>{{ label }}</title>
    <g fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round">
      <path d="M12 3l2.4 6.6L21 12l-6.6 2.4L12 21l-2.4-6.6L3 12l6.6-2.4Z" />
    </g>
  </svg>
</template>

<style scoped>
.harness {
  flex: none;
  object-fit: contain;
}

svg.harness {
  color: var(--vr-color-text-muted);
}
</style>
