import { computed, shallowRef } from 'vue';
import { createBackend } from '../lib/config-file/backend';
import { createFileText } from '../lib/config-file/fileText';
import type { ParseFailure } from '../lib/config-file/parse';
import { layoutText, parseLayout, type Layout } from './layout';

const backend = createBackend('layout');
const parsed = shallowRef<Layout | null>(null);
const parseError = shallowRef<ParseFailure | null>(null);
const loaded = shallowRef(false);

function parseText(next: string): void {
  const result = parseLayout(next);
  if (!result.ok) {
    parseError.value = result.error;
    return;
  }
  parseError.value = null;
  parsed.value = result.layout;
  backend.remember(next);
}

const file = createFileText(backend, parseText);

export const savedLayout = parsed;
export const layoutLoaded = computed(() => loaded.value || file.ioError.value !== null);

export function startLayout(): void {
  file.start(() => (loaded.value = true));
}

export function saveLayout(layout: Layout): void {
  if (parseError.value) return;
  const text = layoutText(layout);
  if (text !== file.text.value) file.save(text);
}
