import { computed, shallowReactive, watch } from 'vue';
import type { Blueprint } from './blueprint';

type Point = { x: number; y: number };

export function useBlueprintHistory<Selection>(
  blueprint: () => Blueprint | undefined,
  positions: Map<string, Point>,
  selection: () => Selection,
) {
  type Snapshot = { content: string; selection: Selection };
  const past = shallowReactive<Snapshot[]>([]);
  const future = shallowReactive<Snapshot[]>([]);
  const serialize = () => JSON.stringify({ graph: blueprint(), positions: [...positions] });
  let current = serialize();
  let pending: Selection | undefined;
  let previousField: EventTarget | null = null;
  let field: EventTarget | null = null;

  watch([blueprint, serialize], ([graph, content], [previous]) => {
    if (graph !== previous) {
      past.length = future.length = 0;
      previousField = null;
    } else if (current !== content) {
      if (!field || field !== previousField) {
        past.push({ content: current, selection: pending ?? selection() });
        if (past.length > 30) past.shift();
      }
      future.length = 0;
      previousField = field;
    }
    current = content;
    pending = undefined;
    field = null;
  }, { flush: 'post' });

  function restore(from: Snapshot[], to: Snapshot[]) {
    const graph = blueprint();
    if (!graph) return;
    const target = from.pop();
    if (!target) return;
    to.push({ content: current, selection: selection() });
    previousField = field = null;
    pending = undefined;
    current = target.content;
    const restored: { graph: Blueprint; positions: [string, Point][] } = JSON.parse(current);
    for (const key of Object.keys(graph)) Reflect.deleteProperty(graph, key);
    Object.assign(graph, restored.graph);
    positions.clear();
    for (const [id, point] of restored.positions) positions.set(id, point);
    return target.selection;
  }

  return {
    checkpoint() { pending = selection(); },
    input(target: EventTarget) { field = target; },
    blur() { previousField = field = null; },
    canUndo: computed(() => past.length > 0),
    canRedo: computed(() => future.length > 0),
    undo: () => restore(past, future),
    redo: () => restore(future, past),
  };
}
