<script setup lang="ts">
import { t } from '../lib/i18n/i18n';
import { useDock } from '../model/dock';
import { VButton } from './kit';

const { drawerOpen } = useDock();
</script>

<template>
  <VButton class="phone-menu" text severity="secondary" :aria-label="t('mobile.navLabel')" aria-haspopup="dialog"
    aria-controls="phone-navigation" :aria-expanded="drawerOpen" data-testid="mobile-menu" @click="drawerOpen = true">
    <template #icon><span class="lines" aria-hidden="true" /></template>
  </VButton>
</template>

<style scoped>
.lines { display: grid; gap: 6px; width: 18px; }
.lines::before, .lines::after { content: ''; height: 2px; border-radius: 2px; background: currentColor; }
.lines::after { width: 65%; }
</style>
