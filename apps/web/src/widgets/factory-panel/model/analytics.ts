const DAY_MS = 24 * 60 * 60 * 1000;
const MERGE_NOT_OBSERVABLE = 'merge_not_observable';

export type Delivery = {
  key: string;
  run: string;
  started_at: number;
  merged_at: number | null;
  state: string;
  profile: string | null;
  mode: string | null;
  owner_answers: number | null;
  interventions: number | null;
  interventions_gap?: string | null;
  recorded_interventions: number;
  automatic_retries: number;
  first_pass: boolean | null;
  first_pass_gap: string | null;
  rework: number | null;
  failed_stages: { stage: string | null; role: string; count: number }[];
  tokens: number | null;
};

export type HubDeliveries = { hub: string; deliveries: Delivery[] | null; truncated: boolean };

export type HubDelivery = Delivery & { id: string; hub: string };

export type Period = 7 | 30 | 90 | 'all';

type Span = { after: number; until: number };

export type Gap = { code: string | null; count: number };

export type Ratio = { low: number; high: number | null; known: number; exact: boolean };

type Summary = {
  deliveries: HubDelivery[];
  merged: number;
  interventions: { recorded: number; ratio: Ratio | null; gaps: Gap[] };
  firstPass: { accepted: number; ratio: Ratio | null; gaps: Gap[] };
  lead: number | null;
  rework: { returned: number; known: number };
  unmerged: number;
};

export type Analytics = {
  current: Summary;
  previous: Summary | null;
  incomplete: boolean;
  previousIncomplete: boolean;
};

export const mergeObservable = (delivery: Delivery): boolean => delivery.first_pass_gap !== MERGE_NOT_OBSERVABLE;

export const failedStages = (delivery: Delivery): number => delivery.failed_stages.reduce((sum, stage) => sum + stage.count, 0);

const anchor = (delivery: Delivery): number => delivery.merged_at ?? delivery.started_at;

function median(values: number[]): number | null {
  const sorted = [...values].sort((a, b) => a - b);
  const upper = sorted[Math.floor(sorted.length / 2)];
  const lower = sorted[Math.floor((sorted.length - 1) / 2)];
  return upper === undefined || lower === undefined ? null : (upper + lower) / 2;
}

const effort = (delivery: Delivery): number[] => [
  delivery.interventions ?? delivery.recorded_interventions,
  delivery.first_pass === false ? 1 : 0,
  delivery.rework ?? 0,
  failedStages(delivery),
  anchor(delivery),
];

function byEffort(a: Delivery, b: Delivery): number {
  const other = effort(b);
  return effort(a).reduce((order, value, index) => order || (other[index] ?? 0) - value, 0);
}

function countGaps(codes: (string | null)[]): Gap[] {
  const counts = new Map<string | null, number>();
  for (const code of codes) counts.set(code, (counts.get(code) ?? 0) + 1);
  return [...counts].map(([code, count]) => ({ code, count })).sort((a, b) => b.count - a.count);
}

function summarize(all: HubDelivery[], span: Span): Summary {
  const deliveries = all.filter((delivery) => anchor(delivery) > span.after && anchor(delivery) <= span.until).sort(byEffort);
  const merged = deliveries.filter((delivery) => delivery.merged_at !== null);
  const total = merged.length;
  const recorded = merged.reduce((sum, delivery) => sum + delivery.recorded_interventions, 0);
  const observed = merged.filter((delivery) => delivery.interventions !== null).length;
  const accepted = merged.filter((delivery) => delivery.first_pass === true).length;
  const judged = merged.filter((delivery) => delivery.first_pass !== null).length;
  const reworks = merged.flatMap((delivery) => delivery.rework ?? []);
  return {
    deliveries,
    merged: total,
    interventions: {
      recorded,
      ratio: recorded || observed ? { low: recorded / total, high: null, known: observed, exact: observed === total } : null,
      gaps: countGaps(merged.flatMap((delivery) => (delivery.interventions === null ? [delivery.interventions_gap ?? null] : []))),
    },
    firstPass: {
      accepted,
      ratio: judged ? { low: accepted / total, high: (accepted + total - judged) / total, known: judged, exact: judged === total } : null,
      gaps: countGaps(merged.flatMap((delivery) => (delivery.first_pass === null ? [delivery.first_pass_gap] : []))),
    },
    lead: median(merged.flatMap((delivery) => (delivery.merged_at === null ? [] : delivery.merged_at - delivery.started_at))),
    rework: { returned: reworks.filter((moves) => moves > 0).length, known: reworks.length },
    unmerged: deliveries.filter((delivery) => delivery.merged_at === null && mergeObservable(delivery)).length,
  };
}

export function analyze(hubs: HubDeliveries[], period: Period, now: number): Analytics {
  const all = hubs.flatMap(({ hub, deliveries }) => (deliveries ?? []).map((delivery): HubDelivery => ({ ...delivery, id: JSON.stringify([hub, delivery.run, delivery.key]), hub })));
  const reportedSince = Math.max(-Infinity, ...hubs.filter((hub) => hub.truncated).map((hub) => Math.min(...(hub.deliveries ?? []).map(anchor))));
  const length = period === 'all' ? Infinity : period * DAY_MS;
  const from = now - length;
  const incomplete = reportedSince > from;
  if (period === 'all') return { current: summarize(all, { after: from, until: Infinity }), previous: null, incomplete, previousIncomplete: false };
  const previousIncomplete = reportedSince > from - length;
  return {
    current: summarize(all, { after: from, until: Infinity }),
    previous: previousIncomplete ? null : summarize(all, { after: from - length, until: from }),
    incomplete,
    previousIncomplete,
  };
}
