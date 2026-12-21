<script setup lang="ts">
import { vTooltip } from './kit';
import { computed } from 'vue';
import type { Person } from '../api/connectors/api';

const props = defineProps<{ person: Pick<Person, 'name' | 'username'> }>();

const label = computed(() => props.person.name || props.person.username);
</script>

<template>
  <span class="person-name vr-truncate" v-tooltip="label">{{ label }}</span>
</template>

<style scoped>
.person-name {
  word-break: keep-all;
}
</style>
