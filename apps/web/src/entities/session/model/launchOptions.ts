import { computed, ref, watch, type Ref } from 'vue';
import { profileFamily } from '../../../shared/api/providers';
import { useSettings } from '../../../shared/config/settings/store';
import { useLaunchChoices } from './launchChoices';

export function useLaunchOptions(profile: Readonly<Ref<string | null>>) {
  const { values } = useSettings();
  const family = computed(() => profile.value && (profileFamily(profile.value) ?? profile.value));
  const { models } = useLaunchChoices(profile, family);
  const model = ref<string | null>(null);
  const effort = ref<string | null>(null);

  function reset() {
    const setting = values.value;
    const matches = profile.value === setting['sessions.default_kind'];
    const configuredModel = setting['sessions.default_model'].trim();
    const configuredEffort = setting['sessions.default_effort'].trim();
    model.value = matches && configuredModel ? configuredModel : null;
    effort.value = matches && configuredEffort ? configuredEffort : null;
  }

  watch(profile, reset, { immediate: true, flush: 'sync' });
  watch([model, models], ([next, options]) => {
    const selected = options.find((option) => option.value === next?.trim());
    if (effort.value && selected?.efforts.length && !selected.efforts.includes(effort.value.trim())) effort.value = null;
  });

  return { family, model, effort, reset };
}
