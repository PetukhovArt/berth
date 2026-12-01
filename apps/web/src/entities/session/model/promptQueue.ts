import { shallowRef, watch } from 'vue';
import { acpPrompt, isAcpAgent, sendInput, sessionKey, useBerth, type AcpQueuedPrompt, type SessionRef } from './berth';
import { useSessionStates } from './sessionState';

const STORE_KEY = 'berth.promptQueue';
const LOCK = 'berth.promptQueue';
const SETTLE_MS = 15000;

type Queued = { id: number; text: string };
type Store = Readonly<Record<string, readonly Queued[]>>;

const NONE: readonly AcpQueuedPrompt[] = [];

function isQueued(value: unknown): value is Queued {
  return !!value && typeof value === 'object' && 'id' in value && typeof value.id === 'number' && 'text' in value && typeof value.text === 'string';
}

function read(): Store {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(STORE_KEY) ?? '{}');
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return {};
    const store: Record<string, Queued[]> = {};
    for (const [agent, items] of Object.entries(parsed)) {
      const valid = Array.isArray(items) ? items.filter(isQueued) : [];
      if (valid.length) store[agent] = valid;
    }
    return store;
  } catch {
    return {};
  }
}

const queues = shallowRef<Store>(read());

function write(agent: string, items: readonly Queued[]): void {
  const next: Record<string, readonly Queued[]> = { ...read() };
  if (items.length) next[agent] = items;
  else delete next[agent];
  queues.value = next;
  try {
    if (Object.keys(next).length) localStorage.setItem(STORE_KEY, JSON.stringify(next));
    else localStorage.removeItem(STORE_KEY);
  } catch {
    return;
  }
}

function exclusive<T>(run: () => Promise<T>): Promise<T> {
  return navigator.locks ? navigator.locks.request(LOCK, run) : run();
}

export function submitPrompt(session: SessionRef, text: string): Promise<void> {
  if ('Agent' in session && isAcpAgent(session.Agent)) return acpPrompt(session.Agent, text);
  return sendInput(session, `\x1b[200~${text}\x1b[201~`).then(() => sendInput(session, '\r'));
}

export async function promptAgent(agent: string, text: string): Promise<void> {
  if (!isAcpAgent(agent) && useSessionStates().value.get(sessionKey({ Agent: agent }))?.status === 'running') queuePrompt(agent, text);
  else await submitPrompt({ Agent: agent }, text);
}

export function queuedPromptsOf(agent: string): readonly AcpQueuedPrompt[] {
  return queues.value[agent]?.map((item) => ({ id: item.id, prompt: { text: item.text, attachments: [] } })) ?? NONE;
}

export function queuePrompt(agent: string, text: string): void {
  const items = read()[agent] ?? [];
  const id = Math.max(Date.now(), ...items.map((item) => item.id + 1));
  write(agent, [...items, { id, text }]);
}

export function editQueuedPrompt(agent: string, id: number, text: string): void {
  write(agent, (read()[agent] ?? []).map((item) => (item.id === id ? { id, text } : item)));
}

export function removeQueuedPrompt(agent: string, id: number): void {
  write(agent, (read()[agent] ?? []).filter((item) => item.id !== id));
}

function take(agent: string, id?: number): Queued | undefined {
  const items = read()[agent] ?? [];
  const item = id === undefined ? items[0] : items.find((entry) => entry.id === id);
  if (item) write(agent, items.filter((entry) => entry !== item));
  return item;
}

function putBack(agent: string, item: Queued): void {
  write(agent, [item, ...(read()[agent] ?? []).filter((entry) => entry.id !== item.id)]);
}

export async function sendQueuedPromptNow(agent: string, id: number): Promise<void> {
  const item = await exclusive(async () => take(agent, id));
  if (!item) return;
  try {
    await submitPrompt({ Agent: agent }, item.text);
  } catch (e) {
    putBack(agent, item);
    throw e;
  }
}

export function initPromptQueue(): () => void {
  const berth = useBerth();
  if (!berth) return () => undefined;
  const sending = new Set<string>();
  const due = (agent: string) => {
    const entity = berth.entities.value.agents.get(agent);
    return !!entity && entity.alive && entity.status === 'finished';
  };

  function settled(agent: string): Promise<void> {
    return new Promise((resolve) => {
      const done = () => {
        clearTimeout(timer);
        stop();
        resolve();
      };
      const timer = setTimeout(done, SETTLE_MS);
      const stop = watch(
        () => due(agent),
        (now) => {
          if (!now) done();
        },
      );
    });
  }

  async function send(agent: string): Promise<boolean> {
    const item = await exclusive(async () => (due(agent) ? take(agent) : undefined));
    if (!item) return false;
    try {
      await submitPrompt({ Agent: agent }, item.text);
    } catch {
      putBack(agent, item);
      return false;
    }
    await settled(agent);
    return true;
  }

  async function flush(agent: string) {
    sending.add(agent);
    const sent = await send(agent).finally(() => sending.delete(agent));
    if (sent && queues.value[agent]?.length && due(agent)) void flush(agent);
  }

  const onStorage = (event: StorageEvent) => {
    if (event.key === STORE_KEY || event.key === null) queues.value = read();
  };
  window.addEventListener('storage', onStorage);
  const stop = watch(
    () => Object.keys(queues.value).filter((agent) => due(agent) && !sending.has(agent)),
    (agents) => agents.forEach((agent) => void flush(agent)),
    { immediate: true },
  );
  return () => {
    stop();
    window.removeEventListener('storage', onStorage);
  };
}
