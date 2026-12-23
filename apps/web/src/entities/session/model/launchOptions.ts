import { computed, ref, watch, type Ref } from 'vue';
import { profileFamily } from '../../../shared/api/providers';
import { useLaunchChoices } from './launchChoices';

export function useLaunchOptions(profile: Readonly<Ref<string | null>>) {
  const family = computed(() => profile.value && (profileFamily(profile.value) ?? profile.value));
  const { models, knownEffortsFor } = useLaunchChoices(profile, family);
  const model = ref<string | null>(null);
  const effort = ref<string | null>(null);

  function reset() {
    model.value = null;
    effort.value = null;
  }

  watch(profile, reset, { immediate: true, flush: 'sync' });
  watch([model, models], ([next]) => {
    const efforts = knownEffortsFor(next?.trim() || null);
    if (effort.value && efforts && !efforts.includes(effort.value.trim())) effort.value = null;
  });

  return { family, model, effort, reset };
}
