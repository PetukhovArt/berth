import { onScopeDispose, shallowRef } from 'vue';
import type { DockviewPanelApi } from 'dockview-vue';
import { BerthCallError, call, describeError } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import type { Delivery, HubDeliveries } from './analytics';

const REFETCH_MS = 60_000;
const EMBEDDED_HUB = 'embedded';
const ACCESS_REFUSED = /\((401|403)\)$/;

export type FactoryItem = {
  hub: string;
  key: string;
  state: string;
  updated_at: number;
  live_run: string | null;
  waiting: boolean;
  waiting_for?: string;
  card?: { seq: number; text: string };
  owner_answers: number;
  revision?: string;
  moves?: Record<string, Record<string, number>>;
  assigned?: { role: string; harness?: string; model?: string; machine: string }[];
  latest?: {
    role: string;
    stage?: string;
    agent?: string;
    machine?: string;
    status?: string;
    tokens?: number;
    cost_usd?: number;
  };
};

type RoleBaseline = { hub: string; role: string; runs: number; median_ms: number | null; median_tokens: number | null };

export type Outlier = {
  hub: string;
  key: string;
  run: string;
  role: string;
  stage: string | null;
  at: number;
  duration_ms: number | null;
  tokens: number | null;
  time_over_median: number | null;
  tokens_over_median: number | null;
};

type FactoryHub = {
  hub: string;
  error?: string;
  view?: { items: Omit<FactoryItem, 'hub'>[]; roles: Omit<RoleBaseline, 'hub'>[]; outliers: Omit<Outlier, 'hub'>[]; deliveries?: Delivery[]; deliveries_truncated?: boolean };
};

export type FactoryData = {
  waiting: FactoryItem[];
  byState: { state: string; items: FactoryItem[] }[];
  roles: RoleBaseline[];
  outliers: Outlier[];
  hubs: HubDeliveries[];
  errors: { hub: string; message: string; refused: boolean }[];
};

export const hubLabel = (hub: string): string => (hub === EMBEDDED_HUB ? t('factory.results.personalHub') : hub);

function deliveriesOf({ hub, view }: FactoryHub): HubDeliveries[] {
  if (!view) return [];
  return [{ hub, deliveries: view.deliveries ?? null, truncated: view.deliveries_truncated ?? false }];
}

function gather(hubs: FactoryHub[]): FactoryData {
  const items = hubs.flatMap(({ hub, view }) => (view?.items ?? []).map((item) => ({ ...item, hub })));
  const states = new Map<string, FactoryItem[]>();
  for (const item of items.filter((i) => !i.waiting)) states.set(item.state, [...(states.get(item.state) ?? []), item]);
  return {
    waiting: items.filter((i) => i.waiting),
    byState: [...states].map(([state, list]) => ({ state, items: list })).sort((a, b) => b.items.length - a.items.length),
    roles: hubs.flatMap(({ hub, view }) => (view?.roles ?? []).map((role) => ({ ...role, hub }))),
    outliers: hubs.flatMap(({ hub, view }) => (view?.outliers ?? []).map((outlier) => ({ ...outlier, hub }))).sort((a, b) => b.at - a.at),
    hubs: hubs.flatMap(deliveriesOf),
    errors: hubs.flatMap(({ hub, error }) => (error ? [{ hub, message: error, refused: ACCESS_REFUSED.test(error) }] : [])),
  };
}

async function readFactory(): Promise<FactoryData> {
  const reply = await call({ Factory: {} });
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  const parsed = JSON.parse(reply.Hub.json) as { hubs?: FactoryHub[] };
  return gather(parsed.hubs ?? []);
}

export function useFactory(panel?: DockviewPanelApi) {
  const data = shallowRef<FactoryData | null>(null);
  const failure = shallowRef<string | null>(null);
  const loading = shallowRef(false);
  const updatedAt = shallowRef<number | null>(null);
  let generation = 0;

  async function refresh() {
    const mine = ++generation;
    loading.value = true;
    try {
      const next = await readFactory();
      if (mine !== generation) return;
      data.value = next;
      failure.value = null;
      updatedAt.value = Date.now();
    } catch (error) {
      if (mine === generation) failure.value = describeError(error);
    } finally {
      if (mine === generation) loading.value = false;
    }
  }

  void refresh();
  const hidden = () => document.visibilityState !== 'visible' || (panel !== undefined && !panel.isVisible);
  const timer = setInterval(() => {
    if (!hidden()) void refresh();
  }, REFETCH_MS);
  const shown = panel?.onDidVisibilityChange((event) => {
    if (event.isVisible) void refresh();
  });
  onScopeDispose(() => {
    clearInterval(timer);
    shown?.dispose();
  });

  return { data, failure, loading, updatedAt, refresh };
}
