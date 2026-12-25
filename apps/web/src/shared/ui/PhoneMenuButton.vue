<script setup lang="ts">
import { t } from '../lib/i18n/i18n';
import { useDock } from '../model/dock';
import { usePhoneAttentionCount } from '../model/phone-navigation-scope';
import { VBadge, VButton } from './kit';

const { drawerOpen } = useDock();
const attention = usePhoneAttentionCount();
</script>

<template>
  <VButton class="phone-menu vr-badge-host" text severity="secondary" :aria-label="attention ? t('mobile.navAttention', { count: attention }) : t('mobile.navLabel')" aria-haspopup="dialog"
    aria-controls="phone-navigation" :aria-expanded="drawerOpen" data-testid="mobile-menu" @click="drawerOpen = true">
    <template #icon>
      <span class="lines" aria-hidden="true" />
      <VBadge v-if="attention" class="attention" :value="attention > 99 ? '99+' : attention" severity="danger" aria-hidden="true" data-testid="mobile-menu-attention" />
    </template>
  </VButton>
</template>

<style scoped>
.attention {
  position: absolute;
  inset-block-start: -2px;
  inset-inline-end: -2px;
  pointer-events: none;
  font-variant-numeric: tabular-nums;
  box-shadow: 0 0 0 2px var(--vr-color-canvas);
}
.lines { display: grid; gap: 6px; width: 18px; }
.lines::before, .lines::after { content: ''; height: 2px; border-radius: 2px; background: currentColor; }
.lines::after { width: 65%; }
</style>
