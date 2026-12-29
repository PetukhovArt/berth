import type { Exit, State } from './blueprint';

type PlacedState = { id: string; position: { x: number; y: number } };
type Connection = { source: string; sourceHandle: string; target: string; targetHandle: string };

function exitHandle(back: boolean, index?: number) {
  const name = back ? 'return' : 'out';
  return index == null ? name : name + '-' + index;
}

export function linkHandles(source: string, back: boolean, index?: number, sourceHandle = exitHandle(back, index)) {
  return { sourceHandle, targetHandle: 'in-' + source + '-' + sourceHandle };
}

function crossesState(edge: Connection, layout: PlacedState[]) {
  const from = layout.find(node => node.id === edge.source)?.position;
  const to = layout.find(node => node.id === edge.target)?.position;
  if (!from || !to) return false;
  return layout.some(({ position: { x, y } }) =>
    x > Math.min(from.x, to.x) && x < Math.max(from.x, to.x)
    && y > Math.min(from.y, to.y) - 78 && y < Math.max(from.y, to.y) + 78);
}

export function blueprintPorts(node: PlacedState, layout: PlacedState[], edges: Connection[], kind: State['kind'] | undefined, exits: Exit[], fallbacks: string[]) {
  const inputs: string[] = [];
  const outputs: string[] = [];
  const top = [...fallbacks];
  const bottom: string[] = [];
  for (const edge of edges) {
    if (edge.target !== node.id && edge.source !== node.id) continue;
    if (edge.sourceHandle.startsWith('return')) {
      if (edge.target === node.id) bottom.push(edge.targetHandle);
    } else if (edge.sourceHandle.startsWith('fallback-') || crossesState(edge, layout)) {
      if (edge.target === node.id) top.push(edge.targetHandle);
      if (edge.source === node.id && !top.includes(edge.sourceHandle)) top.push(edge.sourceHandle);
    } else if (edge.target === node.id) inputs.push(edge.targetHandle);
  }
  inputs.push('in');
  bottom.push('back');
  if (kind !== 'end') {
    exits.forEach((exit, index) => {
      if (exit.to === undefined) return;
      const handle = exitHandle(!!exit.rounds, index);
      if (!top.includes(handle)) (exit.rounds ? bottom : outputs).push(handle);
    });
    if (!top.includes('out')) outputs.push('out');
    bottom.push('return');
  }
  return { inputs, outputs, top, bottom };
}
