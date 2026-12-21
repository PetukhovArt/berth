import { computed } from 'vue';
import { SETTINGS } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';
import { fontScale } from '../../../shared/ui/appearance';
import { useIsPhone } from '../../../shared/ui/kit';

const { values, set, reset } = useSettings();

const phone = useIsPhone();
const zoomKey = computed(() => phone.value ? 'chat.phone_zoom' : 'chat.zoom');
export const chatFontScale = computed(() => fontScale.value * (values.value[zoomKey.value] / 100));

export function zoomChat(step: -1 | 0 | 1): void {
  const key = zoomKey.value;
  if (step === 0) reset(key);
  else set(key, values.value[key] + step * SETTINGS[key].step);
}
