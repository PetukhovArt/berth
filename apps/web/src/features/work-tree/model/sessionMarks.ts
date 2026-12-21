import { computed, shallowRef } from 'vue';
import { externalKey, isHarness, useBerth, type ExternalSession, type SessionNode } from '../../../entities/session';
import { profileFamily } from '../../../shared/api/providers';
import { t } from '../../../shared/lib/i18n/i18n';
import type { WorkNode } from './tree';

const STORAGE_KEY = 'berth.sidebar.sessionMarks';
const RECORD_PREFIX = STORAGE_KEY + '.';
const MARKS = ['pinned', 'later'] as const;
type Mark = (typeof MARKS)[number];
type Marks = Record<Mark, readonly string[]>;
type SessionIdentity = Pick<SessionNode, 'ref' | 'key'> | Pick<ExternalSession, 'harness' | 'id'>;

function markKeys(session: SessionIdentity, linked?: ExternalSession): string[] {
  if (!('key' in session)) return [externalKey(session)];
  if (linked && 'Terminal' in session.ref) return [externalKey(linked), session.key];
  if ('Agent' in session.ref) {
    const agent = useBerth()?.entities.value.agents.get(session.ref.Agent);
    const provider = agent?.acp_provider ?? agent?.kind;
    const harness = provider ? profileFamily(provider) ?? provider : null;
    if (agent?.session_id && isHarness(harness)) return [session.key, externalKey({ harness, id: agent.session_id })];
  }
  return [session.key];
}

export function workNodeMarkKeys(node: WorkNode): string[] {
  const identity = node.data?.session ?? node.data?.external;
  return identity ? markKeys(identity, node.data?.linked) : [];
}

function recordKey(mark: Mark, identity: string): string {
  return RECORD_PREFIX + mark + ':' + identity;
}

function legacyMarks(raw: string | null): Record<Mark, Set<string>> {
  const keys = (value: unknown) => new Set(Array.isArray(value) ? value.filter((key): key is string => typeof key === 'string' && key.length > 0) : []);
  try {
    const data: unknown = JSON.parse(raw ?? 'null');
    if (data && typeof data === 'object' && 'pinned' in data && 'later' in data) {
      return { pinned: keys(data.pinned), later: keys(data.later) };
    }
  } catch { }
  return { pinned: new Set(), later: new Set() };
}

let memoryOnly = false;

function readMarks(fallback: Marks = { pinned: [], later: [] }): Marks {
  if (memoryOnly) return fallback;
  try {
    const sets = legacyMarks(localStorage.getItem(STORAGE_KEY));
    for (let index = 0; index < localStorage.length; index++) {
      const key = localStorage.key(index);
      if (!key?.startsWith(RECORD_PREFIX)) continue;
      for (const mark of MARKS) {
        const prefix = recordKey(mark, '');
        if (!key.startsWith(prefix)) continue;
        const identity = key.slice(prefix.length);
        const value = localStorage.getItem(key);
        if (identity && value === '1') sets[mark].add(identity);
        else if (identity && value === '0') sets[mark].delete(identity);
      }
    }
    return { pinned: [...sets.pinned], later: [...sets.later] };
  } catch {
    memoryOnly = true;
    return fallback;
  }
}

const marks = shallowRef(readMarks());
export const pinnedSessionKeys = computed(() => new Set(marks.value.pinned));
export const laterSessionKeys = computed(() => new Set(marks.value.later));
window.addEventListener('storage', ({ key }) => {
  if (key === null || key === STORAGE_KEY || key.startsWith(RECORD_PREFIX)) marks.value = readMarks(marks.value);
});

function toggleMark(mark: Mark, identity: readonly string[]) {
  const first = identity[0];
  if (!first) return;
  const before = readMarks(marks.value);
  const keys = before[mark];
  const removing = identity.some(key => keys.includes(key));
  const next = { ...before, [mark]: removing ? keys.filter(key => !identity.includes(key)) : [first, ...keys] };
  marks.value = next;
  if (memoryOnly) return;
  try {
    if (removing) {
      for (const key of identity) if (keys.includes(key)) localStorage.setItem(recordKey(mark, key), '0');
    } else {
      localStorage.setItem(recordKey(mark, first), '1');
    }
    marks.value = readMarks(next);
  } catch {
    memoryOnly = true;
  }
}

export function sessionMarkActions(session: SessionIdentity, linked?: ExternalSession) {
  const identity = markKeys(session, linked);
  return [
    { key: 'pin-session', label: t(identity.some(key => pinnedSessionKeys.value.has(key)) ? 'workbench.sessionView.unpinSession' : 'workbench.sessionView.pinSession'), command: () => toggleMark('pinned', identity) },
    { key: 'later-session', label: t(identity.some(key => laterSessionKeys.value.has(key)) ? 'workbench.sessionView.removeFromLater' : 'workbench.sessionView.moveToLater'), command: () => toggleMark('later', identity) },
  ];
}
