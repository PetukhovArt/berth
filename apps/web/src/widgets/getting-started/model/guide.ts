import { shallowRef } from 'vue';
import { resolvePaletteOpener } from '../../../shared/lib/commands/context';

export const gettingStartedOpen = shallowRef(false);

let previousFocus: HTMLElement | null = null;

export function openGettingStarted(): void {
  previousFocus = resolvePaletteOpener(document.activeElement);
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
