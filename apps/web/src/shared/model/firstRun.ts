import { shallowRef } from 'vue';
import { navigate } from './nav';

const KEY = 'berth.firstRun.dismissed';

function readState(): string | null {
  try {
    return localStorage.getItem(KEY);
  } catch {
    return null;
  }
}

function writeState(value: '0' | '1'): void {
  try {
    localStorage.setItem(KEY, value);
  } catch {
    return;
  }
}

const initial = readState();

export const firstRunActive = shallowRef(false);
export const firstRunDismissed = shallowRef(initial === '1');
export const firstRunOpen = shallowRef(initial === '0');

export function openFirstRun(): void {
  firstRunDismissed.value = false;
  firstRunOpen.value = true;
  writeState('0');
}

export function dismissFirstRun(): void {
  firstRunDismissed.value = true;
  firstRunOpen.value = false;
  writeState('1');
}

export function reopenFirstRun(): void {
  openFirstRun();
  void navigate({ kind: 'agents' });
}
