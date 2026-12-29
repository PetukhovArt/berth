import type { Connection } from '@vue-flow/core';
import type { Blueprint, Exit } from './blueprint';

export type BlueprintLink = {
  source: string;
  sourceHandle: string;
  target: string;
  index?: number;
};

export function fallbackHandles(graph: Blueprint, exits: Exit[]) {
  return graph.session === 'per-stage'
    ? exits.flatMap((exit, i) => exit.rounds && exit.to !== undefined ? ['fallback-' + i] : [])
    : [];
}

function output(graph: Blueprint, source: string, handle: string, index?: number) {
  const gate = graph.gates.find(item => item.state === source);
  if (gate && (handle === 'out' || handle === 'return')) {
    const key = handle === 'out' ? 'approve' : 'reject';
    return { kind: 'gate' as const, target: gate[key], set(target: string) { gate[key] = target; } };
  }
  const exits = graph.stages.find(item => item.state === source)?.exits;
  if (!exits) return;
  if (fallbackHandles(graph, exits).includes(handle)) {
    const i = Number(handle.slice('fallback-'.length));
    const exit = exits[i];
    if (!exit) return;
    return {
      kind: 'fallback' as const, index: i, target: exit['x-berth']?.on_exhausted, exit,
      set(target: string) {
        if (target) (exit['x-berth'] ??= {}).on_exhausted = target;
        else if (exit['x-berth']) delete exit['x-berth'].on_exhausted;
      },
    };
  }
  const port = /^(out|return)(?:-(\d+))?$/.exec(handle);
  if (!port) return;
  const i = port[2] ? Number(port[2]) : index ?? -1;
  const exit = exits[i];
  if (port[2] && (!exit || exit.to === undefined || !!exit.rounds !== (port[1] === 'return'))) return;
  return { kind: 'work' as const, index: i, exits, exit, target: exit?.to, set(target: string) { if (exit) exit.to = target; } };
}

export function changeLink(graph: Blueprint, connection: Connection | null, previous?: BlueprintLink) {
  const old = previous && output(graph, previous.source, previous.sourceHandle, previous.index);
  if (previous && (!old || old.target !== previous.target)) return;
  if (!connection) {
    if (old && previous) return () => {
      old.set('');
      return previous;
    };
    return;
  }
  const { source, target, sourceHandle } = connection;
  if (!sourceHandle || source === target || !graph.states.some(state => state.id === target)) return;
  const same = previous?.source === source && previous.sourceHandle === sourceHandle;
  const next = same ? old : output(graph, source, sourceHandle);
  if (!next || (old && old.kind !== next.kind)) return;
  if (same ? next.target === target : next.target) return;
  if (next.kind !== 'work') {
    if (next.kind === 'fallback' && next.exit.to === target) return;
    return () => {
      if (!same) old?.set('');
      next.set(target);
      return { source, index: next.kind === 'fallback' ? next.index : undefined };
    };
  }
  const moving = old?.kind === 'work' && !same ? old : undefined;
  if (moving && (next.exit || moving.exits === next.exits)) return;
  const exit = moving?.exit ?? next.exit;
  const fallback = exit?.['x-berth']?.on_exhausted;
  if (fallback && (fallback === target || fallback === source)) return;
  if (next.exit) return () => {
    next.set(target);
    return { source, index: next.index };
  };
  if (moving && sourceHandle === 'return' && !exit?.rounds) return;
  const unconditional = next.exits.findIndex(item => !item.when);
  if (exit && !exit.when && unconditional >= 0) return;
  const index = unconditional < 0 ? next.exits.length : unconditional;
  return () => {
    if (moving) moving.exits.splice(moving.index, 1);
    const branch: Exit = { ...exit, to: target };
    if (!exit && sourceHandle === 'return') branch.rounds = 3;
    if (!exit && unconditional >= 0) branch.when = { field: 'status', in: [] };
    next.exits.splice(index, 0, branch);
    return { source, index };
  };
}
