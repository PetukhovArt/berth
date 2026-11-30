import { shallowRef, toValue, watch, type MaybeRefOrGetter, type ShallowRef } from 'vue';
import { useScope, visibleInterval } from '../../../shared/lib/scope';
import { sessionKey, type ContextFill } from './berth';
import { getMetrics } from './metrics';

const REFRESH_MS = 15_000;

export function useContextFill(key: MaybeRefOrGetter<string | null | undefined>): ShallowRef<ContextFill | null> {
  const fill = shallowRef<ContextFill | null>(null);
  const scope = useScope();

  async function refresh() {
    const wanted = toValue(key);
    if (!wanted) {
      fill.value = null;
      return;
    }
    try {
      const snapshot = await scope.load(getMetrics());
      if (wanted !== toValue(key)) return;
      fill.value = snapshot.sessions.find((metrics) => sessionKey(metrics.session) === wanted)?.context ?? null;
    } catch {
      if (wanted === toValue(key)) fill.value = null;
    }
  }

  watch(
    () => toValue(key),
    () => {
      fill.value = null;
      void refresh();
    },
    { immediate: true },
  );
  visibleInterval(scope, REFRESH_MS, () => {
    if (toValue(key)) void refresh();
  });
  return fill;
}
