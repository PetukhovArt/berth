import { shallowRef } from 'vue';
import { readContext } from './context';
import { chordFromEvent, isTypingChord, type Chord } from './keys';
import { pendingNextLabel, resolveSequence, startKeymap } from './keymap';
import { getAction, isAvailable, runAction } from './registry';

const SEQUENCE_TIMEOUT_MS = 1500;

type Capture = (chord: Chord) => void;

let capture: Capture | null = null;
const pending = shallowRef<readonly Chord[]>([]);
let timer: ReturnType<typeof setTimeout> | undefined;
let installed = false;

export function captureChords(handler: Capture): () => void {
  capture = handler;
  return () => {
    if (capture === handler) capture = null;
  };
}

export function pendingKey(actionId: string): string | null {
  if (!pending.value.length) return null;
  const context = readContext(null);
  const action = getAction(actionId);
  if (!action || !isAvailable(action, context)) return null;
  return pendingNextLabel(context, pending.value, actionId);
}

function swallow(event: KeyboardEvent): void {
  event.preventDefault();
  event.stopPropagation();
}

function clearPending(): void {
  pending.value = [];
  clearTimeout(timer);
}

function exactAction(chords: readonly Chord[], context: ReturnType<typeof readContext>): string | null {
  const { exact } = resolveSequence(context, chords);
  const action = exact === null ? undefined : getAction(exact);
  return action && isAvailable(action, context) ? action.id : null;
}

function candidates(chord: Chord, typing: boolean): Chord[][] {
  if (!pending.value.length) return [[chord]];
  const sequences = [[...pending.value, chord]];
  const [prefix] = pending.value;
  if (prefix?.code === 'Space' && prefix.ctrl && chord.ctrl && pending.value.length === 1) {
    sequences.push([prefix, { ...chord, ctrl: false }]);
  }
  if (!typing) sequences.push([chord]);
  return sequences;
}

function onKeyDown(event: KeyboardEvent): void {
  if (event.isComposing) return;
  const chord = chordFromEvent(event);
  if (!chord) return;
  if (event.repeat) {
    if (!capture) {
      const context = readContext(event.target);
      if (exactAction([chord], context)) swallow(event);
    }
    return;
  }
  if (capture) {
    swallow(event);
    capture(chord);
    return;
  }
  const context = readContext(event.target);
  const typing = isTypingChord(chord) && (context.inputFocus || context.terminalFocus);
  if (typing && !pending.value.length) return;
  if (pending.value.length && chord.code === 'Escape' && !chord.ctrl && !chord.alt && !chord.shift && !chord.meta) {
    clearPending();
    swallow(event);
    return;
  }
  for (const sequence of candidates(chord, typing)) {
    const { longer } = resolveSequence(context, sequence);
    const action = exactAction(sequence, context);
    if (longer) {
      swallow(event);
      clearTimeout(timer);
      pending.value = sequence;
      timer = setTimeout(() => {
        pending.value = [];
        if (action) runAction(action);
      }, SEQUENCE_TIMEOUT_MS);
      return;
    }
    if (action) {
      clearPending();
      swallow(event);
      runAction(action, context);
      return;
    }
  }
  if (pending.value.length) {
    clearPending();
    swallow(event);
  }
}

export function initKeymap(): () => void {
  if (installed) return () => undefined;
  installed = true;
  startKeymap();
  window.addEventListener('keydown', onKeyDown, true);
  return () => {
    window.removeEventListener('keydown', onKeyDown, true);
    clearPending();
    installed = false;
  };
}
