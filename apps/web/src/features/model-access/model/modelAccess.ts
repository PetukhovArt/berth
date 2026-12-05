import { onScopeDispose, shallowRef } from 'vue';
import { changeModelAccess, describeError, modelAccessHubs, onHubChanged, type HubAccess, type ModelChange } from '../../../entities/session';

export function useModelAccess() {
  const hubs = shallowRef<HubAccess[] | null>(null);
  const failure = shallowRef<string | null>(null);
  const busy = shallowRef<ReadonlySet<string>>(new Set());
  const errors = shallowRef<ReadonlyMap<string, string>>(new Map());
  let generation = 0;

  async function refresh() {
    const mine = ++generation;
    try {
      const next = await modelAccessHubs();
      if (mine !== generation) return;
      hubs.value = next;
      failure.value = null;
    } catch (error) {
      if (mine === generation) failure.value = describeError(error);
    }
  }

  function mark(key: string, on: boolean, message: string | null) {
    const nextBusy = new Set(busy.value);
    if (on) nextBusy.add(key);
    else nextBusy.delete(key);
    busy.value = nextBusy;
    const nextErrors = new Map(errors.value);
    if (message === null) nextErrors.delete(key);
    else nextErrors.set(key, message);
    errors.value = nextErrors;
  }

  async function run(key: string, hub: string, ...changes: ModelChange[]): Promise<boolean> {
    if (busy.value.has(key)) return false;
    mark(key, true, null);
    try {
      let reply: HubAccess | null = null;
      for (const change of changes) reply = await changeModelAccess(hub, change);
      const fresh = reply;
      if (fresh) hubs.value = (hubs.value ?? []).map((entry) => (entry.hub === hub ? fresh : entry));
      mark(key, false, null);
      return true;
    } catch (error) {
      mark(key, false, describeError(error));
      return false;
    }
  }

  onScopeDispose(onHubChanged(() => void refresh()));
  void refresh();

  return { hubs, failure, busy, errors, refresh, run };
}

export type ModelAccessState = ReturnType<typeof useModelAccess>;
