import { computed, onScopeDispose, shallowRef, triggerRef, watch } from 'vue';
import { remoteConnection } from '../../../bridge';
import { t } from '../../../shared/lib/i18n/i18n';
import { acpHistoryDetail, acpHistoryPage, acpHistorySearch, acpSessionState, describeError, onAcpHistoryGap, onAcpItem, onAcpSession, onAcpTruncated, useBerth, type AcpHistoryPage, type AcpItem, type AcpItemAt, type AcpSessionState } from './berth';

type Row = AcpItemAt & { epoch?: number | null };
type Window = { items: Row[]; older: boolean; newer: boolean; readEpoch?: number };

const CACHE_DETAIL_CHARS = 512 * 1024;

const EMPTY: Window = { items: [], older: false, newer: false };

function slot(items: readonly AcpItemAt[], seq: number): number {
  let low = 0;
  let high = items.length;
  while (low < high) {
    const mid = (low + high) >> 1;
    if (items[mid]!.seq < seq) low = mid + 1;
    else high = mid;
  }
  return low;
}

function isNewer(next: Row, current: Row | undefined): boolean {
  if (!current) return true;
  if (next.epoch != null && current.epoch != null && next.epoch !== current.epoch) return next.epoch > current.epoch;
  return next.revision == null || current.revision == null || next.revision >= current.revision;
}

function upsert(items: Row[], row: Row) {
  const index = slot(items, row.seq);
  if (items[index]?.seq === row.seq) {
    if (isNewer(row, items[index])) items[index] = row;
  } else items.splice(index, 0, row);
}

function merge(a: readonly Row[], b: Iterable<Row>): Row[] {
  const bySeq = new Map(a.map((row) => [row.seq, row]));
  for (const row of b) if (isNewer(row, bySeq.get(row.seq))) bySeq.set(row.seq, row);
  return [...bySeq.values()].sort((first, second) => first.seq - second.seq);
}

const pageRows = (page: AcpHistoryPage): Row[] => page.items.map((row) => ({ ...row, epoch: page.ready_epoch }));
const asWindow = (page: AcpHistoryPage): Window => ({ items: pageRows(page), older: page.has_older, newer: page.has_newer, readEpoch: page.ready_epoch });

export function useChatHistory(agent: string, visible: () => boolean) {
  const berth = useBerth();
  const tail = shallowRef<Window>({ ...EMPTY, items: [] });
  const browse = shallowRef<Window | null>(null);
  const liveItems = computed(() => [...tail.value.items]);
  const items = computed(() => [...(browse.value ?? tail.value).items]);
  const hasOlder = computed(() => (browse.value ?? tail.value).older);
  const hasNewer = computed(() => !!browse.value?.newer);
  const loading = shallowRef(true);
  const reading = shallowRef(false);
  const error = shallowRef<string | null>(null);
  const pageError = shallowRef<string | null>(null);
  const session = shallowRef<AcpSessionState | null>(null);
  const change = shallowRef(0);
  let frame = 0;
  let active = true;
  let generation = 0;
  let sessionVersion = 0;
  let sessionRead: { generation: number; work: Promise<void> } | null = null;
  let syncedEpoch: number | null | undefined;
  let readingEpoch: number | null | undefined;
  let resync = false;
  let needsSync = true;
  let syncWork: Promise<void> | null = null;
  let viewVersion = 0;
  const patches = new Set<Map<number, Row>>();
  const detailRequests = new Map<string, Promise<AcpItem>>();
  let recentDetail: { key: string; item: AcpItem } | undefined;

  function schedule() {
    if (frame) return;
    const publish = () => {
      frame = 0;
      triggerRef(tail);
      triggerRef(browse);
    };
    if (document.hidden) publish();
    else frame = requestAnimationFrame(publish);
  }

  function put(event: AcpItemAt) {
    const at = { ...event, epoch: berth?.readyEpoch.value };
    for (const patch of patches) if (isNewer(at, patch.get(at.seq))) patch.set(at.seq, at);
    if (!visible() && loading.value) return;
    if (!tail.value.older || at.seq >= (tail.value.items[0]?.seq ?? 0)) upsert(tail.value.items, at);
    const shown = browse.value;
    if (shown?.items.length && at.seq >= shown.items[0]!.seq && at.seq <= shown.items.at(-1)!.seq) upsert(shown.items, at);
    schedule();
  }

  onScopeDispose(onAcpItem((from, at) => { if (from === agent) put(at); }));
  onScopeDispose(onAcpSession((from, state) => {
    if (from !== agent) return;
    sessionVersion++;
    session.value = state;
  }));
  onScopeDispose(onAcpTruncated((from, fromSeq) => {
    if (from !== agent) return;
    generation++;
    const keep = (window: Window) => ({ ...window, items: window.items.filter((row) => row.seq < fromSeq) });
    tail.value = keep(tail.value);
    if (browse.value) {
      const shown = keep(browse.value);
      browse.value = shown.items.length ? shown : null;
    }
    change.value++;
    requestSync();
  }));
  onScopeDispose(onAcpHistoryGap(() => {
    generation++;
    change.value++;
    requestSync();
  }));
  onScopeDispose(() => {
    active = false;
    generation++;
    cancelAnimationFrame(frame);
  });

  async function refreshWindow(previous: Window, version: number, keepThrough?: number): Promise<Window> {
    const first = previous.items[0]?.seq;
    if (first === undefined) return asWindow(await acpHistoryPage(agent));
    const last = keepThrough ?? Number.POSITIVE_INFINITY;
    const fresh: Row[] = [];
    let after = first - 1;
    let newer = false;
    let older = false;
    let readEpoch: number | undefined;
    for (;;) {
      const page = await acpHistoryPage(agent, { after });
      if (!active || generation !== version || (readEpoch !== undefined && readEpoch !== page.ready_epoch)) throw new Error(t('chat.history.changed'));
      if (after === first - 1) {
        older = page.has_older;
        readEpoch = page.ready_epoch;
      }
      fresh.push(...pageRows(page).filter((row) => row.seq <= last));
      const end = page.items.at(-1)?.seq;
      newer = page.has_newer || (end !== undefined && end > last);
      if (!page.has_newer || end === undefined || end >= last) break;
      if (end <= after) throw new Error(t('chat.history.changed'));
      after = end;
    }
    return { items: fresh, older, newer, readEpoch };
  }

  function withPatches(window: Window, patch: Map<number, Row>): Window {
    const min = window.older ? (window.items[0]?.seq ?? 0) : 0;
    const max = window.newer ? (window.items.at(-1)?.seq ?? 0) : Number.POSITIVE_INFINITY;
    return { ...window, items: merge(window.items, [...patch.values()].filter((row) => (window.readEpoch === undefined || row.epoch == null || window.readEpoch === row.epoch) && row.seq >= min && row.seq <= max)) };
  }

  function readSession(): Promise<void> {
    const current = generation;
    if (sessionRead) {
      if (sessionRead.generation === current) return sessionRead.work;
      return sessionRead.work.then(() => active && generation === current ? readSession() : undefined);
    }
    const version = sessionVersion;
    const work = acpSessionState(agent).then((value) => {
      if (active && generation === current && sessionVersion === version) session.value = value;
    }).catch(() => undefined).finally(() => { sessionRead = null; });
    sessionRead = { generation: current, work };
    return work;
  }

  async function ensureSession() {
    if (session.value) return;
    await sessionRead?.work;
    if (active && !session.value) await readSession();
  }

  async function synchronize() {
    needsSync = false;
    const generationAtStart = generation;
    readingEpoch = berth?.readyEpoch.value;
    const viewAtStart = viewVersion;
    const wasBrowse = browse.value;
    const patch = new Map<number, Row>();
    patches.add(patch);
    const state = readSession();
    try {
      const next = loading.value || !tail.value.items.length
        ? asWindow(await acpHistoryPage(agent))
        : await refreshWindow(tail.value, generationAtStart);
      const old = wasBrowse ? await refreshWindow(wasBrowse, generationAtStart, wasBrowse.items.at(-1)?.seq) : null;
      if (!active || generation !== generationAtStart) return;
      const currentEpoch = berth?.readyEpoch.value;
      if (next.readEpoch !== undefined && ((currentEpoch != null && next.readEpoch !== currentEpoch) || (old && old.readEpoch !== next.readEpoch))) return;
      tail.value = withPatches(next, patch);
      if (old && viewVersion === viewAtStart) browse.value = old.items.length ? withPatches(old, patch) : null;
      error.value = null;
      syncedEpoch = next.readEpoch ?? readingEpoch;
      if (syncedEpoch === currentEpoch) {
        resync = false;
        needsSync = false;
      }
    } catch (e) {
      if (active && generation === generationAtStart && !resync) error.value = describeError(e);
    } finally {
      patches.delete(patch);
      if (active && generation === generationAtStart && !resync) loading.value = false;
      await state;
    }
  }

  function reload(): Promise<void> {
    if (syncWork) return syncWork;
    if (!items.value.length) loading.value = true;
    syncWork = (async () => {
      do {
        resync = false;
        await synchronize();
      } while (active && visible() && resync);
    })().finally(() => { syncWork = null; });
    return syncWork;
  }

  function requestSync() {
    needsSync = true;
    if (!visible()) return;
    if (syncWork) resync = true;
    else void reload();
  }

  watch([() => berth?.readyEpoch.value, () => berth?.connection.value.state, remoteConnection, visible], ([epoch, linkState, remoteState, shown], [before, , , wasShown]) => {
    if (linkState !== 'connected' || (remoteState && remoteState !== 'connected') || epoch == null) {
      syncedEpoch = undefined;
      return;
    }
    if (shown && !wasShown && needsSync && !syncWork) {
      void reload();
      return;
    }
    if (epoch === before || epoch === syncedEpoch) return;
    if (syncWork && readingEpoch == null) {
      readingEpoch = epoch;
      return;
    }
    change.value++;
    requestSync();
  }, { flush: 'sync' });
  if (visible()) void reload();

  async function adjacent(direction: 'older' | 'newer', beforeApply: () => void): Promise<boolean> {
    if (syncWork) await syncWork;
    const showing = browse.value ?? tail.value;
    const edge = direction === 'older' ? showing.items[0]?.seq : showing.items.at(-1)?.seq;
    if (!active || reading.value || !showing[direction] || edge === undefined) return false;
    const before = direction === 'older';
    const current = ++viewVersion;
    const version = generation;
    const epoch = berth?.readyEpoch.value;
    const wasBrowse = !!browse.value;
    const patch = new Map<number, Row>();
    patches.add(patch);
    reading.value = true;
    pageError.value = null;
    try {
      const page = await acpHistoryPage(agent, before ? { before: edge } : { after: edge });
      if (page.ready_epoch !== undefined && page.ready_epoch !== epoch && syncWork) await syncWork;
      if (!active || version !== generation || current !== viewVersion ||
          (page.ready_epoch !== undefined && berth?.readyEpoch.value != null && page.ready_epoch !== berth.readyEpoch.value)) return false;
      const latest = wasBrowse ? browse.value : tail.value;
      if (!latest || edge !== (before ? latest.items[0]?.seq : latest.items.at(-1)?.seq)) return false;
      const window = withPatches({
        items: merge(latest.items, pageRows(page)),
        older: before ? page.has_older : latest.older,
        newer: before ? latest.newer : page.has_newer,
        readEpoch: page.ready_epoch,
      }, patch);
      beforeApply();
      if (wasBrowse && !window.newer) {
        tail.value = { ...window, items: merge(window.items, tail.value.items) };
        browse.value = null;
      } else if (wasBrowse) browse.value = window;
      else tail.value = window;
      return true;
    } catch (e) {
      if (active && version === generation && current === viewVersion) pageError.value = describeError(e);
      return false;
    } finally {
      patches.delete(patch);
      reading.value = false;
    }
  }

  async function reach(seq: number, cancelled: () => boolean): Promise<boolean> {
    if (syncWork) await syncWork;
    if (!active || cancelled()) return false;
    if (items.value.some((row) => row.seq === seq)) {
      viewVersion++;
      return true;
    }
    if (tail.value.items.some((row) => row.seq === seq)) {
      viewVersion++;
      browse.value = null;
      return true;
    }
    const current = ++viewVersion;
    const version = generation;
    const patch = new Map<number, Row>();
    patches.add(patch);
    try {
      const page = await acpHistoryPage(agent, { around: seq });
      if (!active || version !== generation || current !== viewVersion || (page.ready_epoch !== undefined && berth?.readyEpoch.value != null && page.ready_epoch !== berth.readyEpoch.value) || cancelled() || !page.items.some((row) => row.seq === seq)) return false;
      browse.value = withPatches(asWindow(page), patch);
      return true;
    } finally {
      patches.delete(patch);
    }
  }

  function goLatest() {
    viewVersion++;
    browse.value = null;
    pageError.value = null;
  }

  function detail(seq: number, id: string): Promise<AcpItem> {
    const key = `${seq}:${id}`;
    if (recentDetail?.key === key) return Promise.resolve(recentDetail.item);
    const existing = detailRequests.get(key);
    if (existing) return existing;
    const current = generation;
    const result = (async () => {
      const chunks: string[] = [];
      let offset = 0;
      for (;;) {
        const part = await acpHistoryDetail(agent, seq, id, offset);
        if (!active || generation !== current || part.seq !== seq || part.detail_id !== id) throw new Error(t('chat.history.changed'));
        chunks.push(part.chunk);
        if (part.next_offset === null) {
          const json = chunks.join('');
          const item = JSON.parse(json) as AcpItem;
          if (json.length <= CACHE_DETAIL_CHARS) recentDetail = { key, item };
          return item;
        }
        if (part.next_offset <= offset) throw new Error(t('chat.history.changed'));
        offset = part.next_offset;
      }
    })().finally(() => { detailRequests.delete(key); });
    detailRequests.set(key, result);
    return result;
  }

  async function search(query: string, cancelled: () => boolean): Promise<number[]> {
    const matches: number[] = [];
    const current = generation;
    let after: number | null = null;
    do {
      const page = await acpHistorySearch(agent, query, after);
      if (!active || cancelled()) return [];
      if (generation !== current || (after !== null && page.next_after !== null && page.next_after <= after)) throw new Error(t('chat.history.changed'));
      matches.push(...page.matches);
      after = page.next_after;
    } while (after !== null);
    return matches;
  }

  return { items, liveItems, loading, reading, error, pageError, hasOlder, hasNewer, session, ensureSession, change, reload, adjacent, reach, goLatest, detail, search };
}
