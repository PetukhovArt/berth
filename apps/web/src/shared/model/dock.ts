import { computed, effectScope, onActivated, onBeforeUnmount, onDeactivated, shallowRef, watch } from 'vue';
import type { DockviewApi, DockviewReadyEvent, GroupviewPanelState } from 'dockview-vue';
import { useIsPhone } from '../ui/kit';
import { t } from '../lib/i18n/i18n';
import type { PlainKey } from '../lib/i18n/translate';
import type { Params } from '../lib/i18n/types';
import { navigate, view } from './nav';
import { layoutIds, layoutOf, singleStack, toDockview, withTabs, type Layout } from './layout';

export const titleKey = (key: PlainKey, params?: Params) => ({ titleKey: key, titleParams: params });

export function panelTitle(title: string | undefined, params: Record<string, unknown> | undefined): string {
  return typeof params?.titleKey === 'string' ? t(params.titleKey as PlainKey, params.titleParams as Params | undefined) : (title ?? '');
}

export type PanelSpec = { id: string; component: string; title: string; params?: Record<string, unknown>; renderer?: 'always' };
export type PanelPosition = { referencePanel: string; direction: 'within' | 'right' | 'below' | 'left' };
type DockHooks = {
  keep?: (id: string) => boolean;
  ready?: (api: DockviewApi) => void;
  change?: (api: DockviewApi) => void;
  layout?: (api: DockviewApi) => void;
};
type Reviver = (id: string) => PanelSpec | undefined;
type PanelState = (id: string) => GroupviewPanelState | undefined;

const panelState = (spec: PanelSpec): GroupviewPanelState => ({ id: spec.id, contentComponent: spec.component, title: spec.title, params: spec.params ?? {}, ...(spec.renderer ? { renderer: spec.renderer } : {}) });

function shownPanels(dock: DockviewApi): ReadonlySet<string> {
  const groups = dock.hasMaximizedGroup() ? dock.groups.filter((group) => group.api.isMaximized()) : dock.groups;
  return new Set(groups.flatMap((group) => (group.activePanel ? [group.activePanel.id] : [])));
}

export function splitPosition(api: DockviewApi): PanelPosition | undefined {
  return api.activePanel ? { referencePanel: api.activePanel.id, direction: 'right' } : undefined;
}

function createDock() {
  const mobile = useIsPhone();
  const api = shallowRef<DockviewApi | null>(null);
  const activeKey = shallowRef<string | null>(null);
  const activeLabel = shallowRef<{ title?: string; params?: Record<string, unknown> }>({});
  const activeTitle = computed(() => panelTitle(activeLabel.value.title, activeLabel.value.params));
  const visible = shallowRef(false);
  const shown = shallowRef<ReadonlySet<string>>(new Set());
  const openPanelIds = shallowRef<ReadonlySet<string>>(new Set());
  const detail = shallowRef(false);
  const drawerOpen = shallowRef(false);
  const switching = shallowRef(false);
  const pending: ((api: DockviewApi) => void)[] = [];
  const hooks: DockHooks[] = [];
  const revivers = new Set<Reviver>();
  let carried: { layout: Layout; states: Map<string, GroupviewPanelState> } | null = null;
  let loading = false;
  let phoneMaximized = false;

  function hook(next: DockHooks) {
    hooks.push(next);
  }

  function revivable(reviver: Reviver) {
    revivers.add(reviver);
  }

  function revive(id: string): PanelSpec | undefined {
    for (const reviver of revivers) {
      const panel = reviver(id);
      if (panel) return panel;
    }
    return undefined;
  }

  function changed(dock: DockviewApi) {
    shown.value = shownPanels(dock);
    for (const each of hooks) each.change?.(dock);
  }

  function flush() {
    const dock = api.value;
    if (!dock || !visible.value) return;
    for (const run of pending.splice(0)) run(dock);
  }

  function withDock(run: (api: DockviewApi) => void, reveal = true) {
    if (view.value.kind !== 'agents') void navigate({ kind: 'agents' });
    if (reveal && mobile.value) {
      drawerOpen.value = false;
      detail.value = true;
    }
    pending.push(run);
    flush();
  }

  function openPanel(panel: PanelSpec, at: boolean | PanelPosition = false) {
    withDock((dock) => {
      const existing = dock.getPanel(panel.id);
      const position = at === true ? splitPosition(dock) : at || undefined;
      if (existing) existing.api.setActive();
      else dock.addPanel(position ? { ...panel, position } : panel);
    });
  }

  function toggleMaximize(panelId?: string) {
    const dock = api.value;
    if (!dock) return;
    if (dock.hasMaximizedGroup()) {
      dock.exitMaximizedGroup();
      return;
    }
    const panel = panelId ? dock.getPanel(panelId) : dock.activePanel;
    if (panel && dock.groups.length > 1) panel.api.maximize();
  }

  function load(dock: DockviewApi, layout: Layout, state: PanelState) {
    const target = mobile.value ? singleStack(layoutIds(layout.dock), layout.focus) : layout;
    const listed = new Set(layoutIds(target.dock));
    const extra = dock.panels.map((panel) => panel.id).filter((id) => !listed.has(id));
    const data = toDockview(withTabs(target, extra), (id) => dock.getPanel(id)?.toJSON() ?? state(id));
    const snapshot = dock.toJSON();
    loading = true;
    try {
      dock.fromJSON(data, { reuseExistingPanels: true });
    } catch (error) {
      console.error(error);
      dock.fromJSON(snapshot);
    } finally {
      loading = false;
    }
    if (target.focus) dock.getPanel(target.focus)?.api.setActive();
  }

  function applyLayout(layout: Layout): boolean {
    const dock = api.value;
    if (!dock) return false;
    load(dock, layout, (id) => {
      const spec = revive(id);
      return spec ? panelState(spec) : undefined;
    });
    return true;
  }

  function resetLayout(): void {
    const dock = api.value;
    if (!dock) {
      if (carried) carried = { ...carried, layout: singleStack(layoutIds(carried.layout.dock), carried.layout.focus) };
      return;
    }
    if (dock.hasMaximizedGroup()) dock.exitMaximizedGroup();
    const now = layoutOf(dock, () => true);
    load(dock, singleStack(layoutIds(now.dock), now.focus), () => undefined);
  }

  function currentLayout(keep: (id: string) => boolean): Layout | null {
    return api.value ? layoutOf(api.value, keep) : null;
  }

  function oneStackOnPhone(dock: DockviewApi) {
    if (!mobile.value || dock.groups.length < 2 || dock.hasMaximizedGroup()) return;
    dock.activePanel?.api.maximize();
    phoneMaximized = true;
  }

  watch(mobile, (phone) => {
    drawerOpen.value = false;
    const dock = api.value;
    if (phone) {
      if (dock?.activePanel && view.value.kind === 'agents') detail.value = true;
      if (dock) oneStackOnPhone(dock);
      return;
    }
    if (!phoneMaximized) return;
    phoneMaximized = false;
    if (dock?.hasMaximizedGroup()) dock.exitMaximizedGroup();
  });

  function restore(dock: DockviewApi) {
    if (!carried) return;
    const { layout, states } = carried;
    carried = null;
    if (!layoutIds(layout.dock).length) return;
    load(dock, layout, (id) => (hooks.every((each) => each.keep?.(id) ?? true) ? states.get(id) : undefined));
  }

  function useHost() {
    let listeners: { dispose(): void }[] = [];
    visible.value = true;

    function onReady({ api: dock }: DockviewReadyEvent) {
      api.value = dock;
      const syncOpenPanels = () => { openPanelIds.value = new Set(dock.panels.map((panel) => panel.id)); };
      syncOpenPanels();
      listeners = [
        dock.onDidActivePanelChange(({ panel }) => {
          activeKey.value = panel?.id ?? null;
          activeLabel.value = { title: panel?.title, params: panel?.params };
          changed(dock);
        }),
        dock.onDidAddPanel(() => { syncOpenPanels(); changed(dock); }),
        dock.onDidRemovePanel(() => { syncOpenPanels(); changed(dock); }),
        dock.onDidLayoutChange(() => {
          shown.value = shownPanels(dock);
          oneStackOnPhone(dock);
          for (const each of hooks) each.layout?.(dock);
        }),
        dock.onDidLayoutFromJSON(() => {
          syncOpenPanels();
          for (const each of hooks) each.layout?.(dock);
        }),
      ];
      const queued = pending.splice(0);
      restore(dock);
      for (const each of hooks) each.ready?.(dock);
      pending.push(...queued);
      flush();
    }

    onActivated(() => {
      visible.value = true;
      flush();
    });
    onDeactivated(() => {
      visible.value = false;
    });
    onBeforeUnmount(() => {
      const dock = api.value;
      if (dock) carried = { layout: layoutOf(dock, () => true), states: new Map(dock.panels.map((panel) => [panel.id, panel.toJSON()])) };
      for (const listener of listeners) listener.dispose();
      api.value = null;
      shown.value = new Set();
      openPanelIds.value = new Set();
      visible.value = false;
    });

    return { onReady };
  }

  return { api, activeKey, activeTitle, visible, shown, openPanelIds, detail, drawerOpen, switching, hook, revivable, revive, withDock, openPanel, toggleMaximize, applyLayout, resetLayout, currentLayout, isLoading: () => loading, useHost };
}

export function resetDockLayout(): void {
  useDock().resetLayout();
}

let store: ReturnType<typeof createDock> | null = null;

export function useDock() {
  store ??= effectScope(true).run(createDock) as ReturnType<typeof createDock>;
  return store;
}

export function toggleMaximizedGroup(): void {
  useDock().toggleMaximize();
}

export function toggleQuickOpen(): void {
  const { switching } = useDock();
  switching.value = !switching.value;
}
