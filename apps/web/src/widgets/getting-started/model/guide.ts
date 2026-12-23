import { shallowRef } from 'vue';
import { consumePaletteOpener } from '../../../shared/lib/commands/context';

export const gettingStartedOpen = shallowRef(false);

let previousFocus: HTMLElement | null = null;

export function openGettingStarted(opener?: EventTarget | null): void {
  const explicit = opener instanceof HTMLElement && opener.isConnected && opener !== document.body ? opener : null;
  previousFocus = consumePaletteOpener(explicit ?? document.activeElement);
  gettingStartedOpen.value = true;
}

export function closeGettingStarted(): void {
  gettingStartedOpen.value = false;
}

export function restoreGettingStartedFocus(): void {
  const target = previousFocus;
  previousFocus = null;
  if (target?.isConnected) target.focus({ preventScroll: true });
}
