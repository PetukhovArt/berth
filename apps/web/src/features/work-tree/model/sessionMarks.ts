import { computed, shallowRef, watch } from 'vue';
import { externalKey, isHarness, useBerth, type ExternalSession, type SessionNode } from '../../../entities/session';
import { profileFamily } from '../../../shared/api/providers';
import { t } from '../../../shared/lib/i18n/i18n';
import type { WorkNode } from './tree';

const STORAGE_KEY = 'berth.sidebar.sessionMarks';
type Mark = 'pinned' | 'later';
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

function readMarks(): Record<Mark, readonly string[]> {
  try {
    const data: unknown = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? 'null');
    if (data && typeof data === 'object' && 'pinned' in data && 'later' in data) {
      const keys = (value: unknown) => Array.isArray(value) ? value.filter((key): key is string => typeof key === 'string' && key.length > 0) : [];
      return { pinned: keys(data.pinned), later: keys(data.later) };
    }
  } catch { }
  return { pinned: [], later: [] };
}

const marks = shallowRef(readMarks());
export const pinnedSessionKeys = computed(() => new Set(marks.value.pinned));
export const laterSessionKeys = computed(() => new Set(marks.value.later));
watch(marks, value => localStorage.setItem(STORAGE_KEY, JSON.stringify(value)));

function toggleMark(mark: Mark, identity: readonly string[]) {
  const first = identity[0];
  if (!first) return;
  const keys = marks.value[mark];
  marks.value = { ...marks.value, [mark]: identity.some(key => keys.includes(key)) ? keys.filter(key => !identity.includes(key)) : [first, ...keys] };
}

export function sessionMarkActions(session: SessionIdentity, linked?: ExternalSession) {
  const identity = markKeys(session, linked);
  return [
    { key: 'pin-session', label: t(identity.some(key => pinnedSessionKeys.value.has(key)) ? 'workbench.sessionView.unpinSession' : 'workbench.sessionView.pinSession'), command: () => toggleMark('pinned', identity) },
    { key: 'later-session', label: t(identity.some(key => laterSessionKeys.value.has(key)) ? 'workbench.sessionView.removeFromLater' : 'workbench.sessionView.moveToLater'), command: () => toggleMark('later', identity) },
  ];
}
