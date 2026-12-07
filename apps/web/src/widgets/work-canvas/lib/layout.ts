import { MarkerType } from '@vue-flow/core';
import type { Turn, WorkIssue, WorkMap, WorkMergeRequest } from '../../../entities/work';

export const NODE_W = 230;
export const NODE_H = 62;
const COLUMN = NODE_W + 90;
const ROW = NODE_H + 18;
const BLOCK_GAP = 22;

export const TURN_COLOR: Record<Turn, string> = {
  owner: 'var(--vr-status-feedback)',
  ci: 'var(--vr-status-running)',
  reviewer: 'var(--vr-status-idle)',
  merge: 'var(--vr-color-success)',
  factory: 'var(--vr-status-limit)',
};

export type WorkNodeData =
  | { kind: 'epic' | 'issue'; issue: WorkIssue; turn: Turn | null }
  | { kind: 'mr'; mr: WorkMergeRequest; turn: Turn };

type FlowNode = { id: string; type: 'work'; position: { x: number; y: number }; data: WorkNodeData; draggable: false; selectable: false; focusable: false };
type FlowEdge = { id: string; source: string; target: string; type: 'smoothstep'; markerEnd: { type: MarkerType; color: string }; class: string };

export function layoutWork(map: WorkMap): { nodes: FlowNode[]; edges: FlowEdge[] } {
  const nodes: FlowNode[] = [];
  const edges: FlowEdge[] = [];
  const placed = new Set<string>();
  const known = new Set(map.issues.map((issue) => issue.key));
  const node = (id: string, x: number, y: number, data: WorkNodeData) => nodes.push({ id, type: 'work', position: { x, y }, data, draggable: false, selectable: false, focusable: false });
  const edge = (source: string, target: string) => edges.push({ id: `${source}->${target}`, source, target, type: 'smoothstep', markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--vr-color-text-subtle)' }, class: 'work-edge' });
  const mergeRequestsOf = (key: string) => map.mergeRequests.filter((mr) => mr.issues.includes(key));
  let y = 0;

  const placeIssue = (issue: WorkIssue, x: number): number => {
    const top = y;
    const id = `issue:${issue.key}`;
    const mrs = mergeRequestsOf(issue.key);
    mrs.forEach((mr, index) => {
      const mrId = `mr:${mr.key}`;
      if (!placed.has(mr.key)) {
        placed.add(mr.key);
        node(mrId, x + COLUMN, top + index * ROW, { kind: 'mr', mr, turn: mr.turn });
      }
      edge(id, mrId);
    });
    const rows = Math.max(1, mrs.length);
    node(id, x, top + ((rows - 1) * ROW) / 2, { kind: 'issue', issue, turn: issue.turn });
    y = top + rows * ROW;
    return top + ((rows - 1) * ROW) / 2;
  };

  const epics = map.issues.filter((issue) => issue.epic && !issue.parent);
  for (const epic of epics) {
    const children = map.issues.filter((issue) => issue.parent === epic.key);
    const top = y;
    const centers = children.map((child) => placeIssue(child, COLUMN));
    const center = centers.length ? (centers[0]! + centers[centers.length - 1]!) / 2 : top;
    if (!centers.length) y += ROW;
    const id = `epic:${epic.key}`;
    node(id, 0, center, { kind: 'epic', issue: epic, turn: epic.turn });
    for (const child of children) edge(id, `issue:${child.key}`);
    y += BLOCK_GAP;
  }
  const rest = map.issues.filter((issue) => !(issue.epic && !issue.parent) && !(issue.parent && known.has(issue.parent)));
  for (const issue of rest) if (mergeRequestsOf(issue.key).length) placeIssue(issue, COLUMN);
  const alone = rest.filter((issue) => !mergeRequestsOf(issue.key).length);
  const columns = Math.max(1, Math.ceil(Math.sqrt(alone.length / 3)));
  const rows = Math.ceil(alone.length / columns);
  alone.forEach((issue, index) => {
    const column = Math.floor(index / rows);
    node(`issue:${issue.key}`, COLUMN * (column + 1), y + (index % rows) * ROW, { kind: 'issue', issue, turn: issue.turn });
  });
  y += rows * ROW;
  const loose = map.mergeRequests.filter((mr) => !placed.has(mr.key));
  if (loose.length) y += BLOCK_GAP;
  for (const mr of loose) {
    node(`mr:${mr.key}`, COLUMN * 2, y, { kind: 'mr', mr, turn: mr.turn });
    y += ROW;
  }
  return { nodes, edges };
}
