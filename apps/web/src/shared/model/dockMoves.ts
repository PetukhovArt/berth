import { shallowRef } from 'vue';
import type { DockviewApi, DockviewGroupPanel, IDockviewPanel } from 'dockview-vue';
import { t } from '../lib/i18n/i18n';
import { panelTitle, useDock } from './dock';

export type DockSide = 'left' | 'right' | 'up' | 'down';
export type SplitSide = 'right' | 'down';

const ANNOUNCE_MOVED = { left: 'workbench.dock.announce.movedLeft', right: 'workbench.dock.announce.movedRight', up: 'workbench.dock.announce.movedUp', down: 'workbench.dock.announce.movedDown' } as const;
const ANNOUNCE_SPLIT = { right: 'workbench.dock.announce.splitRight', down: 'workbench.dock.announce.splitDown' } as const;

export const dockAnnouncement = shallowRef<{ text: string; n: number }>({ text: '', n: 0 });

function announce(text: string) {
  dockAnnouncement.value = { text, n: dockAnnouncement.value.n + 1 };
}

function panelOf(api: DockviewApi | null, id?: string): IDockviewPanel | undefined {
  if (!api) return undefined;
  return id ? api.getPanel(id) : (api.activePanel ?? undefined);
}

function overlap(a: DOMRect, b: DOMRect, side: DockSide): number {
  return side === 'left' || side === 'right' ? Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) : Math.min(a.right, b.right) - Math.max(a.left, b.left);
}

function gap(a: DOMRect, b: DOMRect, side: DockSide): number {
  if (side === 'left') return a.left - b.right;
  if (side === 'right') return b.left - a.right;
  if (side === 'up') return a.top - b.bottom;
  return b.top - a.bottom;
}

function neighbor(api: DockviewApi, from: DockviewGroupPanel, side: DockSide): DockviewGroupPanel | undefined {
  const own = from.element.getBoundingClientRect();
  let best: DockviewGroupPanel | undefined;
  let bestGap = Number.POSITIVE_INFINITY;
  let bestOverlap = 0;
  for (const group of api.groups) {
    if (group === from) continue;
    const rect = group.element.getBoundingClientRect();
    const shared = overlap(own, rect, side);
    const distance = gap(own, rect, side);
    if (shared <= 0 || distance < -1) continue;
    if (distance < bestGap - 1 || (Math.abs(distance - bestGap) <= 1 && shared > bestOverlap)) {
      best = group;
      bestGap = distance;
      bestOverlap = shared;
    }
  }
  return best;
}

export function canSplitPanel(id?: string): boolean {
  const panel = panelOf(useDock().api.value, id);
  return !!panel && panel.group.panels.length > 1;
}

export function canMovePanel(side: DockSide, id?: string): boolean {
  const api = useDock().api.value;
  const panel = panelOf(api, id);
  return !!api && !!panel && !!neighbor(api, panel.group, side);
}

export function splitPanel(side: SplitSide, id?: string): void {
  const panel = panelOf(useDock().api.value, id);
  if (!panel || panel.group.panels.length < 2) return;
  panel.api.moveTo({ group: panel.group, position: side === 'right' ? 'right' : 'bottom' });
  panel.api.setActive();
  announce(t(ANNOUNCE_SPLIT[side], { title: panelTitle(panel.title, panel.params) }));
}

export function movePanel(side: DockSide, id?: string): void {
  const api = useDock().api.value;
  const panel = panelOf(api, id);
  const target = api && panel ? neighbor(api, panel.group, side) : undefined;
  if (!panel || !target) return;
  panel.api.moveTo({ group: target, position: 'center' });
  panel.api.setActive();
  announce(t(ANNOUNCE_MOVED[side], { title: panelTitle(panel.title, panel.params) }));
}
