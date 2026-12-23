import { shallowRef } from 'vue';
import { palettePreviousFocus } from '../../../shared/lib/commands/context';

export const gettingStartedOpen = shallowRef(false);

let previousFocus: HTMLElement | null = null;

export function openGettingStarted(): void {
  const active = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  const insidePalette = Boolean(active?.closest('[data-testid="command-palette"], [data-testid="quick-switcher"]'));
  previousFocus = !active || active === document.body || insidePalette ? palettePreviousFocus.value : active;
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
