import { computed } from 'vue';
import { useSettings } from '../../../shared/config/settings/store';

const { values, set } = useSettings();

export const chatFocusMode = computed(() => values.value['sessions.focusMode']);

export function setChatFocusMode(enabled: boolean): boolean {
  set('sessions.focusMode', enabled);
  return enabled;
}

export function toggleChatFocusMode(): boolean {
  return setChatFocusMode(!chatFocusMode.value);
}

export type FocusCommand = { kind: 'toggle' } | { kind: 'set'; enabled: boolean } | { kind: 'invalid' };

export function parseFocusCommand(text: string): FocusCommand | null {
  const match = /^\/focus(?:\s+(.+))?$/i.exec(text.trim());
  if (!match) return null;
  const arg = match[1]?.trim().toLowerCase();
  if (!arg) return { kind: 'toggle' };
  if (arg === 'on') return { kind: 'set', enabled: true };
  if (arg === 'off') return { kind: 'set', enabled: false };
  return { kind: 'invalid' };
}
