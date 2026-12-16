import { shallowRef } from 'vue';

type SettingsPreview = 'column' | 'dialog';
const KEY = 'berth.dev.settings-preview';

function initialPreview(): SettingsPreview | null {
  if (!import.meta.env.DEV) return null;
  const saved = sessionStorage.getItem(KEY);
  return saved === 'column' || saved === 'dialog' ? saved : null;
}

export const settingsPreview = shallowRef(initialPreview());

export function selectSettingsPreview(mode: SettingsPreview): void {
  if (!import.meta.env.DEV || !settingsPreview.value) return;
  sessionStorage.setItem(KEY, mode);
  settingsPreview.value = mode;
}
