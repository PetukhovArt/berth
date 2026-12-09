import { computed } from 'vue';
import { SETTINGS } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';
import { fontScale } from '../../../shared/ui/appearance';

const { values, set, reset } = useSettings();

export const chatFontScale = computed(() => fontScale.value * (values.value['chat.zoom'] / SETTINGS['chat.zoom'].default));

export function zoomChat(step: -1 | 0 | 1): void {
  if (step === 0) reset('chat.zoom');
  else set('chat.zoom', values.value['chat.zoom'] + step * SETTINGS['chat.zoom'].step);
}
