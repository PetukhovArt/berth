<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import SharedPersonAvatar from '../../../shared/ui/PersonAvatar.vue';
import type { Person } from '../../../shared/api/connectors/api';
import { avatarSrc } from '../../../shared/lib/atlassian';

const props = defineProps<{ connector: string; person: Person; small?: boolean }>();
const picture = ref<string | null>(null);
const resolved = computed(() => ({ ...props.person, avatar_url: picture.value }));

watch(
  () => [props.connector, props.person.avatar_url] as const,
  async ([connector, url]) => {
    picture.value = null;
    if (!url) return;
    const src = await avatarSrc(connector, url);
    if (props.person.avatar_url === url) picture.value = src;
  },
  { immediate: true },
);
</script>

<template>
  <SharedPersonAvatar :person="resolved" :small="small" />
</template>
