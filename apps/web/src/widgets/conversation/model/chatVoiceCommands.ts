import { suspendWakeWord } from '../../../features/voice-input';
import { useDock } from '../../../shared/model/dock';

type Controls = { dictate: () => void; converse: () => void };
const controls = new Map<string, Controls>();
let recording: (() => void) | null = null;

export function claimChatMic(cancel: () => void): () => void {
  const resumeWake = suspendWakeWord();
  recording?.();
  recording = cancel;
  return () => {
    if (recording === cancel) recording = null;
    resumeWake();
  };
}

export function registerChatVoice(panelId: string, value: Controls): () => void {
  controls.set(panelId, value);
  return () => {
    if (controls.get(panelId) === value) controls.delete(panelId);
  };
}

function activeChat(): Controls | undefined {
  const panelId = useDock().activeKey.value;
  return panelId ? controls.get(panelId) : undefined;
}

export function toggleChatDictation(): void {
  activeChat()?.dictate();
}

export function toggleChatVoice(): void {
  activeChat()?.converse();
}
