<script setup lang="ts">
import { ArrowLeft } from '../../../shared/ui/icons';
import { VButton } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useInboxReturn } from '../model/detour';

const { t } = useI18n();
const { title, back } = useInboxReturn();
</script>

<template>
  <VButton v-if="title !== null" class="inbox-return" text severity="secondary" size="small" :aria-label="t('attention.inbox.backTo', { title })" data-testid="inbox-return" @click="back">
    <ArrowLeft :size="14" /><span>{{ t('attention.inbox.backTo', { title }) }}</span>
  </VButton>
</template>

<style scoped>
.inbox-return { flex: none; justify-content: flex-start; min-width: 0; max-width: 100%; }
.inbox-return svg { flex: none; }
.inbox-return span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
