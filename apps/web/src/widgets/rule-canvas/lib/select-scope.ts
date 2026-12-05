import { inject, provide, type InjectionKey } from 'vue';
import type { InsertAt } from '../../../entities/rule';

export type CanvasActions = {
  select: (key: string) => void;
  selectNode: (key: string, path: string) => void;
  insert: (event: Event, key: string, at: InsertAt) => void;
  move: (key: string, path: string, delta: -1 | 1) => void;
  remove: (target: HTMLElement, key: string, path: string) => void;
};

const NOTHING: CanvasActions = { select: () => undefined, selectNode: () => undefined, insert: () => undefined, move: () => undefined, remove: () => undefined };
const CANVAS_ACTIONS: InjectionKey<CanvasActions> = Symbol('canvas-actions');

export function provideCanvasActions(actions: CanvasActions): void {
  provide(CANVAS_ACTIONS, actions);
}

export function useCanvasActions(): CanvasActions {
  return inject(CANVAS_ACTIONS, NOTHING);
}
