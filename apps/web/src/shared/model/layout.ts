import type { DockviewApi, GroupviewPanelState, Orientation, SerializedDockview } from 'dockview-vue';
import { parseSettings, type ParseFailure } from '../lib/config-file/parse';
import { tr } from '../lib/i18n/translate';

type LayoutStack = { size?: number; tabs: string[]; active?: string };
type LayoutSplit = { size?: number; split: 'row' | 'column'; children: LayoutNode[] };
export type LayoutNode = LayoutStack | LayoutSplit;
export type Layout = { version: 1; dock: LayoutNode; focus?: string };
export type ParsedLayout = { ok: true; layout: Layout | null } | { ok: false; error: ParseFailure };

const GRID = 1000;
const HORIZONTAL = 'HORIZONTAL' as Orientation;
const VERTICAL = 'VERTICAL' as Orientation;

const isSplit = (node: LayoutNode): node is LayoutSplit => 'split' in node;
const round = (value: number) => Math.round(value * 1000) / 1000;
const isRecord = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);

function readNode(value: unknown, path: string, problems: string[]): LayoutNode | null {
  if (!isRecord(value)) {
    problems.push(tr('settings.layout.problem.node', { path }));
    return null;
  }
  const size = value.size;
  if (size !== undefined && (typeof size !== 'number' || !(size > 0))) problems.push(tr('settings.layout.problem.size', { path }));
  const sized = typeof size === 'number' && size > 0 ? { size } : {};
  if ('split' in value) {
    const { split, children } = value;
    if ((split !== 'row' && split !== 'column') || !Array.isArray(children)) {
      problems.push(tr('settings.layout.problem.node', { path }));
      return null;
    }
    const nodes = children.map((child, index) => readNode(child, `${path}.children[${index}]`, problems)).filter((node): node is LayoutNode => node !== null);
    return { ...sized, split, children: nodes };
  }
  const { tabs, active } = value;
  if (!Array.isArray(tabs) || !tabs.every((id) => typeof id === 'string') || (active !== undefined && typeof active !== 'string')) {
    problems.push(tr('settings.layout.problem.node', { path }));
    return null;
  }
  return { ...sized, tabs: tabs as string[], ...(typeof active === 'string' ? { active } : {}) };
}

export function parseLayout(text: string): ParsedLayout {
  const parsed = parseSettings(text);
  if (!parsed.ok) return parsed;
  const value = parsed.object;
  if (!Object.keys(value).length) return { ok: true, layout: null };
  const problems: string[] = [];
  if (value.version !== 1) problems.push(tr('settings.layout.problem.version'));
  const dock = 'dock' in value ? readNode(value.dock, 'dock', problems) : null;
  if (!('dock' in value)) problems.push(tr('settings.layout.problem.dock'));
  if (value.focus !== undefined && typeof value.focus !== 'string') problems.push(tr('settings.layout.problem.focus'));
  if (problems.length || !dock) return { ok: false, error: { message: problems.join('; '), line: null, column: null } };
  return { ok: true, layout: { version: 1, dock, ...(typeof value.focus === 'string' ? { focus: value.focus } : {}) } };
}

function weights(nodes: readonly LayoutNode[]): number[] {
  const given = nodes.map((node) => node.size).filter((size): size is number => size !== undefined && size > 0);
  const fallback = given.length ? given.reduce((sum, size) => sum + size, 0) / given.length : 1;
  return nodes.map((node) => (node.size !== undefined && node.size > 0 ? node.size : fallback));
}

function fractions(nodes: readonly LayoutNode[]): number[] {
  const list = weights(nodes);
  const total = list.reduce((sum, weight) => sum + weight, 0);
  return list.map((weight) => weight / total);
}

function withSize<T extends LayoutNode>(node: T, size: number | undefined): T {
  const { size: _drop, ...rest } = node;
  return (size === undefined ? rest : { ...rest, size }) as T;
}

function prune(node: LayoutNode, keep: (id: string) => boolean, seen: Set<string>): LayoutNode | null {
  if (!isSplit(node)) {
    const tabs = node.tabs.filter((id) => !seen.has(id) && keep(id));
    for (const id of tabs) seen.add(id);
    if (!tabs.length) return null;
    const active = node.active && tabs.includes(node.active) && tabs.length > 1 ? { active: node.active } : {};
    return withSize({ tabs, ...active }, node.size);
  }
  const kept: LayoutNode[] = [];
  const own = weights(node.children);
  node.children.forEach((child, index) => {
    const next = prune(child, keep, seen);
    const weight = own[index] ?? 1;
    if (!next) return;
    if (isSplit(next) && next.split === node.split) {
      const shares = fractions(next.children);
      next.children.forEach((grandchild, at) => kept.push(withSize(grandchild, weight * (shares[at] ?? 0))));
    } else kept.push(withSize(next, weight));
  });
  const [first] = kept;
  if (!first) return null;
  if (kept.length === 1) return withSize(first, node.size);
  const shares = fractions(kept);
  return withSize({ split: node.split, children: kept.map((child, index) => withSize(child, round(shares[index] ?? 0))) }, node.size);
}

export function normalizeLayout(layout: Layout, keep: (id: string) => boolean): Layout {
  const dock = prune(layout.dock, keep, new Set());
  const root = dock ? withSize(dock, undefined) : { tabs: [] };
  const focus = layout.focus && layoutIds(root).includes(layout.focus) ? { focus: layout.focus } : {};
  return { version: 1, dock: root, ...focus };
}

export function layoutIds(node: LayoutNode): string[] {
  return isSplit(node) ? node.children.flatMap(layoutIds) : node.tabs;
}

export function singleStack(ids: readonly string[], focus?: string | null): Layout {
  const tabs = [...new Set(ids)];
  const active = focus && tabs.includes(focus) ? focus : undefined;
  return { version: 1, dock: { tabs, ...(active ? { active } : {}) }, ...(active ? { focus: active } : {}) };
}

function appendTo(node: LayoutNode, extra: readonly string[], target: string | undefined): { node: LayoutNode; done: boolean } {
  if (!isSplit(node)) {
    if (target !== undefined && !node.tabs.includes(target)) return { node, done: false };
    return { node: { ...node, tabs: [...node.tabs, ...extra] }, done: true };
  }
  let done = false;
  const children = node.children.map((child) => {
    if (done) return child;
    const next = appendTo(child, extra, target);
    done = next.done;
    return next.node;
  });
  return { node: { ...node, children }, done };
}

export function withTabs(layout: Layout, extra: readonly string[]): Layout {
  if (!extra.length) return layout;
  const focused = layout.focus ? appendTo(layout.dock, extra, layout.focus) : { node: layout.dock, done: false };
  const dock = focused.done ? focused.node : appendTo(layout.dock, extra, undefined).node;
  return { ...layout, dock };
}

export function layoutText(layout: Layout): string {
  return `${JSON.stringify(layout, null, 2)}\n`;
}

type GridNode = SerializedDockview['grid']['root'];
type GroupState = Exclude<GridNode['data'], GridNode[]>;

function readGrid(node: GridNode, orientation: Orientation): LayoutNode {
  const size = node.size !== undefined && node.size > 0 ? { size: node.size } : {};
  if (node.type === 'leaf') {
    const group = node.data as GroupState;
    return { ...size, tabs: [...group.views], ...(group.activeView ? { active: group.activeView } : {}) };
  }
  const next = orientation === HORIZONTAL ? VERTICAL : HORIZONTAL;
  const children = (node.data as GridNode[]).filter((child) => child.visible !== false).map((child) => readGrid(child, next));
  return { ...size, split: orientation === HORIZONTAL ? 'row' : 'column', children };
}

export function layoutOf(api: DockviewApi, keep: (id: string) => boolean): Layout {
  const { grid } = api.toJSON();
  const focus = api.activePanel?.id;
  return normalizeLayout({ version: 1, dock: readGrid(grid.root as GridNode, grid.orientation), ...(focus ? { focus } : {}) }, keep);
}

export function toDockview(layout: Layout, state: (id: string) => GroupviewPanelState | undefined): SerializedDockview {
  const panels: Record<string, GroupviewPanelState> = {};
  for (const id of layoutIds(layout.dock)) {
    const found = state(id);
    if (found) panels[id] = { ...found, id };
  }
  const normal = normalizeLayout(layout, (id) => id in panels);
  let groups = 0;
  let activeGroup: string | undefined;

  function gridNode(node: LayoutNode, size: number, along: number): GridNode {
    if (!isSplit(node)) {
      const id = `layout-${++groups}`;
      if (normal.focus && node.tabs.includes(normal.focus)) activeGroup = id;
      const activeView = node.active ?? (normal.focus && node.tabs.includes(normal.focus) ? normal.focus : node.tabs[0]);
      return { type: 'leaf', size, data: { id, views: node.tabs, ...(activeView ? { activeView } : {}) } };
    }
    const shares = fractions(node.children);
    return { type: 'branch', size, data: node.children.map((child, index) => gridNode(child, (shares[index] ?? 0) * along, size)) };
  }

  const root: LayoutSplit = isSplit(normal.dock) ? normal.dock : { split: 'row', children: normal.dock.tabs.length ? [normal.dock] : [] };
  const orientation = root.split === 'row' ? HORIZONTAL : VERTICAL;
  const grid = { root: gridNode(root, GRID, GRID), width: GRID, height: GRID, orientation };
  return { grid, panels, ...(activeGroup ? { activeGroup } : {}) };
}
