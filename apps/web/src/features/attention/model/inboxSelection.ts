import { shallowRef } from 'vue';

export const inboxSelecting = shallowRef(false);
export const inboxSelected = shallowRef<ReadonlySet<string>>(new Set());

export function setInboxSelecting(on: boolean): void {
  inboxSelecting.value = on;
  if (!on) inboxSelected.value = new Set();
}

export function toggleInboxSelecting(): void {
  setInboxSelecting(!inboxSelecting.value);
}
