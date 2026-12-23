import { shallowRef } from 'vue';

export const gettingStartedOpen = shallowRef(false);

let previousFocus: HTMLElement | null = null;

export function openGettingStarted(): void {
  previousFocus = document.activeElement instanceof HTMLElement ? document.activeElement : null;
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
