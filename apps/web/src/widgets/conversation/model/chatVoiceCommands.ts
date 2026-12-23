import { useDock } from '../../../shared/model/dock';

type Controls = { dictate: () => void; converse: () => void; toggleMute: () => void };
const controls = new Map<string, Controls>();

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

export function toggleChatVoiceMute(): void {
  activeChat()?.toggleMute();
}
