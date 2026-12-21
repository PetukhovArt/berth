<script setup lang="ts">
import PersonAvatar from './PersonAvatar.vue';
import PersonName from './PersonName.vue';
import type { Person } from '../api/connectors/api';

defineProps<{ person: Person }>();
</script>

<template>
  <span class="person-label">
    <slot name="avatar"><PersonAvatar :person="person" small /></slot>
    <PersonName :person="person" />
  </span>
</template>

<style scoped>
.person-label {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  max-width: 100%;
}
</style>
