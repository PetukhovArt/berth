import type { DockviewApi, DockviewGroupPanel, IDockviewPanel } from 'dockview-vue';

const STORE_KEY = 'berth.dock.tabOrder';
const LIMIT = 500;

function load(): string[] {
  try {
    const value: unknown = JSON.parse(localStorage.getItem(STORE_KEY) ?? '[]');
    return Array.isArray(value) ? value.filter((id): id is string => typeof id === 'string') : [];
  } catch {
    return [];
  }
}

let order = load();

function save() {
  if (order.length > LIMIT) order = order.slice(-LIMIT);
  localStorage.setItem(STORE_KEY, JSON.stringify(order));
}

function forget(id: string) {
  const index = order.indexOf(id);
  if (index < 0) return;
  order.splice(index, 1);
  save();
}

function syncGroup(group: DockviewGroupPanel) {
  const ids = group.panels.map((panel) => panel.id);
  for (const id of ids) if (!order.includes(id)) order.push(id);
  const slots = ids.map((id) => order.indexOf(id)).sort((a, b) => a - b);
  ids.forEach((id, index) => {
    const slot = slots[index];
    if (slot !== undefined) order[slot] = id;
  });
  save();
}

const rank = (id: string) => {
  const index = order.indexOf(id);
  return index < 0 ? Number.POSITIVE_INFINITY : index;
};

function place(panel: IDockviewPanel) {
  if (!order.includes(panel.id)) {
    order.push(panel.id);
    save();
  }
  const group = panel.group;
  const target = group.panels.filter((other) => other !== panel && rank(other.id) < rank(panel.id)).length;
  if (group.panels.indexOf(panel) === target) return;
  const active = group.activePanel === panel;
  panel.api.moveTo({ group, index: target, skipSetActive: !active });
}

export function trackTabOrder(api: DockviewApi, loading: () => boolean): { dispose(): void }[] {
  return [
    api.onDidAddPanel((panel) => {
      if (loading()) return;
      queueMicrotask(() => {
        if (api.getPanel(panel.id) === panel) place(panel);
      });
    }),
    api.onDidRemovePanel((panel) =>
      queueMicrotask(() => {
        if (!api.getPanel(panel.id)) forget(panel.id);
      }),
    ),
    api.onDidMovePanel(({ panel }) => {
      if (!loading()) syncGroup(panel.group);
    }),
    api.onDidLayoutFromJSON(() => {
      for (const group of api.groups) syncGroup(group);
    }),
  ];
}
