<script setup lang="ts">
import { computed } from 'vue';
import { useI18n, type Locale } from '../lib/i18n/i18n';
import { VSelect } from './kit';

defineProps<{ inputId?: string }>();

const { t, locale, setLocale } = useI18n();

const LOCALES: Locale[] = ['en', 'ru'];
const options = computed(() => LOCALES.map((value) => ({ value, label: t(`common.language.${value}`) })));

function select(value: unknown) {
  const next = LOCALES.find((candidate) => candidate === value);
  if (next) setLocale(next);
}
</script>

<template>
  <VSelect :model-value="locale" :options="options" option-label="label" option-value="value" :input-id="inputId" :aria-label="t('settings.def.language.label')" data-testid="language-switch" @update:model-value="select" />
</template>
