import { MarkerType } from '@vue-flow/core';
import { freshSkip, ruleBadge, stepsOf, triggerOf, triggerSummary, TRIGGER_PATH, type GroupLink, type RuleBadge, type RuleGroup, type RuleSkip, type RuleStep, type ShownRule, type StepKind, type StepState } from '../../../entities/rule';

export const NODE_W = 132;
export const NODE_H = 44;
const STEP_X = NODE_W + 24;
const ROW = NODE_H + 20;
const PAD = 14;
const HEAD = 62;
const LABEL = 22;
const LANE_GAP = 22;
const GROUP_GAP_X = 96;
const GROUP_GAP_Y = 40;
const MIN_GROUP_W = 280;
export const LINK_OUT_Y = 48;
export const LINK_IN_Y = 100;

export type StepNodeData = { ruleKey: string; path: string; kind: StepKind | 'trigger'; caption: string; detail: string; badge: RuleBadge | null; skip: RuleSkip | null; nextRunAt: number | null; filtered: boolean; state: StepState | null; ring: boolean };
export type LaneNodeData = { ruleKey: string; name: string; selected: boolean; live: boolean; width: number; height: number };
export type GroupNodeData = { group: RuleGroup; width: number; height: number };

type Base = { id: string; position: { x: number; y: number }; parentNode?: string; zIndex: number; draggable: false; selectable: false; focusable: boolean };
type FlowNode = (Base & { type: 'group'; data: GroupNodeData }) | (Base & { type: 'lane'; data: LaneNodeData }) | (Base & { type: 'step'; data: StepNodeData });
type FlowEdge = {
  id: string;
  source: string;
  target: string;
  sourceHandle?: string;
  targetHandle?: string;
  type: 'smoothstep';
  label?: string;
  zIndex: number;
  markerEnd: { type: MarkerType; color: string };
  class: string;
};

type Tail = { id: string; label?: string };
type Spot = { id: string; col: number; row: number; step: RuleStep | null };
type Placed = { spots: Spot[]; edges: { from: Tail; to: string }[]; entry: string; tails: Tail[] };
type Block = { w: number; h: number; a: number; place: (col: number, row: number) => Placed };

function single(id: string, step: RuleStep | null): Block {
  return { w: 1, h: 1, a: 0, place: (col, row) => ({ spots: [{ id, col, row, step }], edges: [], entry: id, tails: [{ id }] }) };
}

function sequence(blocks: Block[]): Block {
  const a = Math.max(...blocks.map((block) => block.a));
  return {
    w: blocks.reduce((sum, block) => sum + block.w, 0),
    h: Math.max(...blocks.map((block) => a - block.a + block.h)),
    a,
    place(col, row) {
      const result: Placed = { spots: [], edges: [], entry: '', tails: [] };
      let at = col;
      for (const block of blocks) {
        const placed = block.place(at, row + a - block.a);
        result.spots.push(...placed.spots);
        result.edges.push(...placed.edges, ...result.tails.map((from) => ({ from, to: placed.entry })));
        if (!result.entry) result.entry = placed.entry;
        result.tails = placed.tails;
        at += block.w;
      }
      return result;
    },
  };
}

function branch(id: string, step: RuleStep, then: Block | null, otherwise: Block | null): Block {
  if (!then && !otherwise) return single(id, step);
  const top = then?.h ?? 1;
  const bottom = otherwise?.h ?? 1;
  const a = ((then?.a ?? 0) + top + (otherwise?.a ?? 0)) / 2;
  return {
    w: 1 + Math.max(then?.w ?? 0, otherwise?.w ?? 0),
    h: top + bottom,
    a,
    place(col, row) {
      const result: Placed = { spots: [{ id, col, row: row + a, step }], edges: [], entry: id, tails: [] };
      for (const [arm, label, armRow] of [[then, 'then', row], [otherwise, 'else', row + top]] as const) {
        if (!arm) {
          result.tails.push({ id, label });
          continue;
        }
        const placed = arm.place(col + 1, armRow);
        result.spots.push(...placed.spots);
        result.edges.push(...placed.edges, { from: { id, label }, to: placed.entry });
        result.tails.push(...placed.tails);
      }
      return result;
    },
  };
}

function blockOf(ruleKey: string, step: RuleStep): Block {
  const id = `${ruleKey}/${step.path}`;
  if (step.kind !== 'if') return single(id, step);
  const arm = (steps: RuleStep[]) => (steps.length ? sequence(steps.map((inner) => blockOf(ruleKey, inner))) : null);
  return branch(id, step, arm(step.thenSteps), arm(step.elseSteps));
}

type Options = { selected: string | null; paints: ReadonlyMap<string, Map<string, StepState>>; live: ReadonlySet<string>; linkLabel: (work: boolean) => string };

function laneOf(rule: ShownRule, groupId: string, top: number, options: Options) {
  const trigger = triggerOf(rule.ast);
  const triggerId = `${rule.key}/${TRIGGER_PATH}`;
  const lane = sequence([single(triggerId, null), ...stepsOf(rule.ast).map((step) => blockOf(rule.key, step))]);
  const placed = lane.place(0, 0);
  const paint = options.paints.get(rule.key) ?? null;
  const live = options.live.has(rule.key);
  const nodes: FlowNode[] = placed.spots.map((spot) => ({
    id: spot.id,
    type: 'step',
    parentNode: groupId,
    position: { x: PAD + spot.col * STEP_X, y: top + LABEL + spot.row * ROW },
    zIndex: 2,
    draggable: false,
    selectable: false,
    focusable: false,
    data: spot.step
      ? { ruleKey: rule.key, path: spot.step.path, kind: spot.step.kind, caption: spot.step.kind, detail: spot.step.detail, badge: null, skip: null, nextRunAt: null, filtered: false, state: paint?.get(spot.step.path) ?? null, ring: live && paint?.get(spot.step.path) === 'waiting' }
      : { ruleKey: rule.key, path: TRIGGER_PATH, kind: 'trigger', caption: triggerSummary(trigger), detail: trigger.on, badge: ruleBadge(rule), skip: freshSkip(rule), nextRunAt: rule.next_run_at, filtered: trigger.filtered, state: paint?.get(TRIGGER_PATH) ?? null, ring: false },
  }));
  const edges: FlowEdge[] = placed.edges.map((edge, index) => ({
    id: `${rule.key}#${index}`,
    source: edge.from.id,
    target: edge.to,
    type: 'smoothstep',
    label: edge.from.label,
    zIndex: 1,
    markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--vr-color-text-subtle)' },
    class: 'step-edge',
  }));
  return { nodes, edges, cols: lane.w, height: LABEL + (lane.h - 1) * ROW + NODE_H };
}

export type CanvasLayout = { nodes: FlowNode[]; edges: FlowEdge[] };

export function layoutCanvas(groups: RuleGroup[], links: GroupLink[], options: Options): CanvasLayout {
  const nodes: FlowNode[] = [];
  const edges: FlowEdge[] = [];
  const placedAt = new Map<string, number>();
  let x = 0;
  let rowHeight = 0;
  for (const group of groups) {
    const groupId = `group:${group.id}`;
    let top = HEAD;
    let cols = 1;
    const children: FlowNode[] = [];
    const lanes: { rule: ShownRule; top: number; height: number }[] = [];
    for (const rule of group.rules) {
      const lane = laneOf(rule, groupId, top, options);
      children.push(...lane.nodes);
      edges.push(...lane.edges);
      lanes.push({ rule, top, height: lane.height });
      cols = Math.max(cols, lane.cols);
      top += lane.height + LANE_GAP;
    }
    const width = Math.max(MIN_GROUP_W, PAD * 2 + cols * STEP_X - (STEP_X - NODE_W));
    const height = top - LANE_GAP + PAD;
    const position = group.personal && x > 0 ? { x: 0, y: rowHeight + GROUP_GAP_Y } : { x, y: 0 };
    if (!group.personal) {
      placedAt.set(groupId, x);
      x += width + GROUP_GAP_X;
      rowHeight = Math.max(rowHeight, height);
    }
    nodes.push({ id: groupId, type: 'group', position, zIndex: 0, draggable: false, selectable: false, focusable: false, data: { group, width, height } });
    for (const lane of lanes) {
      nodes.push({
        id: `lane:${lane.rule.key}`,
        type: 'lane',
        parentNode: groupId,
        position: { x: 6, y: lane.top - 6 },
        zIndex: 0,
        draggable: false,
        selectable: false,
        focusable: false,
        data: { ruleKey: lane.rule.key, name: lane.rule.name, selected: options.selected === lane.rule.key, live: options.live.has(lane.rule.key), width: width - 12, height: lane.height + 12 },
      });
    }
    nodes.push(...children);
  }
  links.forEach((link, index) => {
    const from = `group:${link.provider}`;
    const to = `group:${link.consumer}`;
    const rightward = (placedAt.get(from) ?? 0) < (placedAt.get(to) ?? 0);
    edges.push({
      id: `link#${index}`,
      source: from,
      target: to,
      sourceHandle: rightward ? 'right-out' : 'left-out',
      targetHandle: rightward ? 'left-in' : 'right-in',
      type: 'smoothstep',
      label: options.linkLabel(link.work),
      zIndex: 0,
      markerEnd: { type: MarkerType.ArrowClosed, color: 'var(--vr-color-text-muted)' },
      class: link.work ? 'link-edge' : 'link-edge dashed',
    });
  });
  return { nodes, edges };
}
