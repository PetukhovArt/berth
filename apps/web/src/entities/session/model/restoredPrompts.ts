import { shallowRef } from 'vue';
import type { AcpAttachment } from './acpAttachment';

type RestoredPrompts = { texts: readonly string[]; attachments: readonly AcpAttachment[] };

const held = shallowRef<ReadonlyMap<string, RestoredPrompts>>(new Map());

export function holdRestored(agent: string, texts: readonly string[], attachments: readonly AcpAttachment[] = []): void {
  if (!texts.length && !attachments.length) return;
  const previous = held.value.get(agent);
  held.value = new Map(held.value).set(agent, {
    texts: [...(previous?.texts ?? []), ...texts],
    attachments: [...(previous?.attachments ?? []), ...attachments],
  });
}

export function restoredPrompts(agent: string): RestoredPrompts | undefined {
  return held.value.get(agent);
}

export function clearRestored(agent: string): void {
  if (!held.value.has(agent)) return;
  const next = new Map(held.value);
  next.delete(agent);
  held.value = next;
}
