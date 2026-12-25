import { computed, shallowRef, watch, type Ref } from 'vue';
import { invoke, isDesktop } from '../../../bridge';
import { useAiAccounts } from '../../../shared/api/connectors/ai';
import { getClaudeProfileStatus, getSubscriptionProfileStatus, isClaudeProfile, isNamedProfile, refreshClaudeProfile, refreshSubscriptionProfile, useProviders } from '../../../shared/api/providers';

export type LimitWindow = {
  group: string | null;
  models: readonly string[];
  durationMinutes: number;
  remainingPercent: number | null;
  resetsAt: number | null;
  usedUsd?: number | null;
  limitUsd?: number | null;
};
export function hasReportedLimit(row: LimitWindow): boolean {
  return row.remainingPercent != null || row.usedUsd != null;
}

export function limitDurationLabel(
  row: LimitWindow,
  t: (key: 'chat.subscriptionLimits.unknownPeriod' | 'chat.subscriptionLimits.fiveHours' | 'chat.subscriptionLimits.oneDay' | 'chat.subscriptionLimits.sevenDays' | 'chat.subscriptionLimits.month' | 'chat.subscriptionLimits.hours' | 'chat.subscriptionLimits.minutes', params?: { n: number }) => string,
): string {
  switch (row.durationMinutes) {
    case 0: return t('chat.subscriptionLimits.unknownPeriod');
    case 300: return t('chat.subscriptionLimits.fiveHours');
    case 1440: return t('chat.subscriptionLimits.oneDay');
    case 10080: return t('chat.subscriptionLimits.sevenDays');
    case 43200: return t('chat.subscriptionLimits.month');
    default: return row.durationMinutes % 60 === 0
      ? t('chat.subscriptionLimits.hours', { n: row.durationMinutes / 60 })
      : t('chat.subscriptionLimits.minutes', { n: row.durationMinutes });
  }
}

type WireWindow = Omit<LimitWindow, 'resetsAt'> & { resetAt: string | null; resetsAtMs: number | null };
type Target = { config: string; attemptedAt: number };
type Snapshot = { target: Target; windows: readonly LimitWindow[]; observedAt: number };
const REFRESH_MS = 180_000;
const SCHEDULER_TICK_MS = 30_000;
const MIN_RETRY_MS = 60_000;
const UNKNOWN_RESET_MAX_AGE_MS = 900_000;
const MAX_IN_FLIGHT = 2;
const SUPPORTED = ['claude', 'codex', 'grok', 'antigravity'] as const;
const targets = new Map<string, Target>();
const snapshots = shallowRef(new Map<string, Snapshot>());
const clock = shallowRef(Date.now());
const pending = new Map<string, Target>();
const running = new Set<string>();
let expireTimer: ReturnType<typeof setTimeout> | undefined;
let initialized = false;

function normalize(windows: WireWindow[]): LimitWindow[] {
  const groupOrder = [...new Set(windows.map(row => row.group))];
  const ordered = [...windows].sort((a, b) => groupOrder.indexOf(a.group) - groupOrder.indexOf(b.group) || a.durationMinutes - b.durationMinutes);
  return ordered.map(({ resetAt, resetsAtMs, ...window }) => {
    const instant = resetsAtMs ?? (resetAt ? Date.parse(resetAt) : NaN);
    return { ...window, resetsAt: Number.isFinite(instant) ? instant : null };
  });
}

const expiresAt = (row: LimitWindow, snapshot: Snapshot) =>
  row.resetsAt ?? snapshot.observedAt + UNKNOWN_RESET_MAX_AGE_MS;

function scheduleExpiration() {
  if (expireTimer !== undefined) clearTimeout(expireTimer);
  const now = Date.now();
  clock.value = now;
  let next = Infinity;
  for (const snapshot of snapshots.value.values()) {
    for (const row of snapshot.windows) {
      const expiration = expiresAt(row, snapshot);
      if (expiration > now) next = Math.min(next, expiration);
    }
  }
  expireTimer = Number.isFinite(next) ? setTimeout(scheduleExpiration, Math.min(next - now, 2_147_483_647)) : undefined;
}

async function refreshProfile(id: string, target: Target) {
  target.attemptedAt = Date.now();
  running.add(id);
  try {
    const windows = normalize(await invoke<WireWindow[]>('subscription_quota_read', { id }));
    if (targets.get(id) !== target) return;
    snapshots.value = new Map(snapshots.value).set(id, { target, windows, observedAt: Date.now() });
    scheduleExpiration();
  } catch {
  } finally {
    running.delete(id);
    drainQueue();
  }
}

function drainQueue() {
  for (const [id, target] of pending) {
    if (running.size >= MAX_IN_FLIGHT) break;
    if (running.has(id)) continue;
    pending.delete(id);
    if (targets.get(id) === target) void refreshProfile(id, target);
  }
}

function prefetchSubscriptionLimits() {
  if (!initialized) return;
  scheduleExpiration();
  const now = clock.value;
  for (const [id, target] of targets) {
    const snapshot = snapshots.value.get(id);
    const expired = snapshot?.windows.some(row => expiresAt(row, snapshot) <= now);
    const age = now - target.attemptedAt;
    if (age >= REFRESH_MS || (expired && age >= MIN_RETRY_MS)) pending.set(id, target);
  }
  drainQueue();
}

export function initSubscriptionLimits(): () => void {
  if (!isDesktop || initialized) return () => undefined;
  initialized = true;
  const providers = useProviders();
  const ai = useAiAccounts();
  const namedChecked = new Set<string>();
  const defaultChecked = new Set<string>();
  void ai.load();

  const stop = watch(() => providers.value.flatMap(row => {
    if (!row.enabled || row.archived || row.found === false) return [];
    const id = row.id;
    if (isNamedProfile(id)) {
      if (isClaudeProfile(id)) {
        const status = getClaudeProfileStatus(id);
        const account = status?.gateway ? (status.gateway_configured && row.limits?.source === 'omnistat' ? row.limits : null)
          : status?.signed_in ? [status.email] : null;
        return [{ id, named: true, probe: !status, config: account ? JSON.stringify(account) : null }];
      }
      const status = getSubscriptionProfileStatus(id);
      return [{ id, named: true, probe: !status, config: status?.signed_in ? JSON.stringify([status.email, status.plan]) : null }];
    }
    const kind = SUPPORTED.find(item => item === id);
    if (!kind) return [];
    const accountKind = kind === 'grok' ? 'grok_build' : kind;
    const status = ai.accounts.value.find(item => item.kind === accountKind);
    const authChanging = !!ai.pending.value[accountKind];
    return [{
      id: kind,
      named: false,
      probe: !authChanging && !!status && ['unchecked', 'signed_out', 'error'].includes(status.status),
      config: !authChanging && status?.status === 'signed_in' ? JSON.stringify([status.account, status.plan]) : null,
    }];
  }), rows => {
    for (const row of rows) {
      if (!row.probe) continue;
      if (row.named) {
        if (namedChecked.has(row.id)) continue;
        namedChecked.add(row.id);
        const check = isClaudeProfile(row.id) ? refreshClaudeProfile : refreshSubscriptionProfile;
        void check(row.id).catch(() => undefined);
      } else {
        const kind = SUPPORTED.find(item => item === row.id);
        if (!kind || defaultChecked.has(kind)) continue;
        defaultChecked.add(kind);
        void ai.recheck(kind === 'grok' ? 'grok_build' : kind);
      }
    }
    const authorized = new Map(rows.flatMap(({ id, config }) => config === null ? [] : [[id, config] as const]));
    const retained = new Map(snapshots.value);
    let invalidated = false;
    for (const [id, target] of targets) {
      if (authorized.get(id) === target.config) continue;
      targets.delete(id);
      pending.delete(id);
      invalidated = retained.delete(id) || invalidated;
    }
    if (invalidated) snapshots.value = retained;
    for (const [id, config] of authorized) {
      if (!targets.has(id)) targets.set(id, { config, attemptedAt: 0 });
    }
    prefetchSubscriptionLimits();
  }, { immediate: true });

  const interval = setInterval(prefetchSubscriptionLimits, SCHEDULER_TICK_MS);
  return () => {
    initialized = false;
    stop();
    clearInterval(interval);
    if (expireTimer !== undefined) clearTimeout(expireTimer);
    expireTimer = undefined;
    targets.clear();
    pending.clear();
    snapshots.value = new Map();
  };
}

export function useSubscriptionLimits(provider: Readonly<Ref<string | null | undefined>>) {
  return computed<readonly LimitWindow[]>(() => {
    const id = provider.value?.replace(/^acp:/, '') ?? '';
    const now = clock.value;
    const snapshot = snapshots.value.get(id);
    return snapshot?.windows.filter(row => expiresAt(row, snapshot) > now) ?? [];
  });
}

export function useExpiredSubscriptionLimits(provider: Readonly<Ref<string | null | undefined>>) {
  return computed<readonly LimitWindow[]>(() => {
    const id = provider.value?.replace(/^acp:/, '') ?? '';
    const now = clock.value;
    const snapshot = snapshots.value.get(id);
    return snapshot?.windows.filter(row => expiresAt(row, snapshot) <= now) ?? [];
  });
}
