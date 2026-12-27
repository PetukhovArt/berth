import { shallowRef, watch } from 'vue';
import { remoteConnection } from '../../../bridge';
import {
  describeError,
  forgeChangeRequest,
  reviewAdapter,
  reviewQueue,
  type ChangeRequestRef,
  type ConnectorView,
  type InboxItem,
  type ReviewQueueNote,
  type ReviewQueueRow,
} from '../../../shared/api/connectors/api';
import { connectorBase } from '../../../entities/repo';
import { visibleInterval, type Scope } from '../../../shared/lib/scope';

const REFRESH_MS = 5 * 60_000;

export type ReviewEntry = {
  adapter: string | null;
  rows: ReviewQueueRow[];
  notes: ReviewQueueNote[];
  error: string | null;
  loading: boolean;
  loadedAt: number;
};

export type Fetched = { item: InboxItem | null; error: string | null; at: number };

export const reviewEntries = shallowRef<ReadonlyMap<string, ReviewEntry>>(new Map());
export const fetchedRows = shallowRef<ReadonlyMap<string, Fetched>>(new Map());

let repos: readonly string[] = [];
const inflight = new Set<string>();
const canLoad = () => remoteConnection.value === null || remoteConnection.value === 'connected';

function patchEntry(repo: string, change: Partial<ReviewEntry>) {
  const current = reviewEntries.value.get(repo) ?? { adapter: null, rows: [], notes: [], error: null, loading: false, loadedAt: 0 };
  reviewEntries.value = new Map(reviewEntries.value).set(repo, { ...current, ...change });
}

const patchAll = (members: readonly string[], change: Partial<ReviewEntry>) => {
  for (const repo of members) patchEntry(repo, change);
};

function loadFailed(members: readonly string[], error: unknown) {
  patchAll(members, canLoad() ? { error: describeError(error), loading: false, loadedAt: Date.now() } : { loading: false });
}

async function runGroup(members: readonly string[]) {
  try {
    const result = await reviewQueue(members[0] ?? '');
    patchAll(members, { adapter: result.adapter, rows: result.rows, notes: result.notes, error: null, loading: false, loadedAt: Date.now() });
  } catch (e) {
    loadFailed(members, e);
  }
}

async function load(list: readonly string[]) {
  if (!canLoad()) return;
  const busy = list.filter((repo) => !reviewEntries.value.get(repo)?.loading);
  patchAll(busy, { loading: true });
  const groups = new Map<string, string[]>();
  await Promise.all(
    busy.map(async (repo) => {
      try {
        const key = await reviewAdapter(repo);
        if (key === null) patchEntry(repo, { adapter: null, rows: [], notes: [], error: null, loading: false, loadedAt: Date.now() });
        else groups.set(key, [...(groups.get(key) ?? []), repo]);
      } catch (e) {
        loadFailed([repo], e);
      }
    }),
  );
  await Promise.all([...groups.values()].map((members) => runGroup(list.filter((repo) => members.includes(repo)))));
}

function refreshReviews() {
  void load(repos);
}

export function syncReviewRepos(list: readonly string[]) {
  const added = list.filter((repo) => !repos.includes(repo));
  repos = list;
  if (added.length) void load(added);
}

export function pollReviews(scope: Scope) {
  scope.add(watch(remoteConnection, (state) => {
    if (state === 'connected') refreshReviews();
  }));
  visibleInterval(scope, REFRESH_MS, refreshReviews, false);
}

export function parseMrUrl(url: string, connectors: readonly ConnectorView[]): ChangeRequestRef | null {
  let parsed: URL;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  const host = parsed.hostname.toLowerCase();
  const path = decodeURIComponent(parsed.pathname).replace(/^\/+/, '');
  const cut = path.search(/\/(-\/)?merge_requests\/\d+/);
  if (cut < 0) return null;
  const number = Number(/merge_requests\/(\d+)/.exec(path)?.[1]);
  const full = path.slice(0, cut);
  for (const connector of connectors) {
    if (connector.kind !== 'gitlab') continue;
    const base = connectorBase(connector.base_url);
    if (!base || base.host !== host) continue;
    const prefix = base.path ? `${base.path}/` : '';
    if (prefix && !full.startsWith(prefix)) continue;
    return { connector: connector.id, project: full.slice(prefix.length), number };
  }
  return null;
}

export function fetchMissing(refs: ReadonlyMap<string, ChangeRequestRef>, known: ReadonlySet<string>, since: number) {
  if (!canLoad()) return;
  for (const [id, ref] of refs) {
    if (known.has(id) || inflight.has(id)) continue;
    const have = fetchedRows.value.get(id);
    if (have && have.at >= since) continue;
    inflight.add(id);
    void forgeChangeRequest(ref)
      .then((found): Fetched => ({ item: { ...found, reasons: ['reviewer'] }, error: null, at: Date.now() }))
      .catch((e): Fetched | null => canLoad() ? { item: have?.item ?? null, error: describeError(e), at: Date.now() } : null)
      .then((result) => {
        inflight.delete(id);
        if (!result) return;
        fetchedRows.value = new Map(fetchedRows.value).set(id, result);
      });
  }
}
