import { shallowRef, watch } from 'vue';

const PINS_KEY = 'berth.tree.workItemPins';

function stored(): string[] {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(PINS_KEY) ?? '[]');
    return Array.isArray(parsed) ? parsed.filter((key): key is string => typeof key === 'string') : [];
  } catch {
    return [];
  }
}

export const workItemPins = shallowRef<readonly string[]>(stored());
watch(workItemPins, (keys) => localStorage.setItem(PINS_KEY, JSON.stringify(keys)));

export function toggleWorkItemPin(key: string): void {
  workItemPins.value = workItemPins.value.includes(key) ? workItemPins.value.filter((other) => other !== key) : [...workItemPins.value, key];
}

export const shortWorkItem = (key: string) => key.slice(key.lastIndexOf('/') + 1);
