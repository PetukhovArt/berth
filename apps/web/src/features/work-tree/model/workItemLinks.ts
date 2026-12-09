import { shallowRef, type ShallowRef } from 'vue';
import { call } from '../../../entities/session';

type FactoryReply = { hubs?: { view?: { items?: { key: string; parent?: string }[] } }[] };

export const workItemParents = shallowRef<ReadonlyMap<string, string>>(new Map());

export async function loadWorkItemParents(): Promise<void> {
  const reply = await call({ Factory: {} }).catch(() => null);
  if (!reply || !('Hub' in reply)) return;
  const parsed = JSON.parse(reply.Hub.json) as FactoryReply;
  const items = (parsed.hubs ?? []).flatMap((hub) => hub.view?.items ?? []);
  workItemParents.value = new Map(items.flatMap((item) => (item.parent ? [[item.key, item.parent] as const] : [])));
}

type Binding = { tracker: { kind: 'github' | 'gitlab' | 'jira'; project: string; host?: string } };

const bindings = new Map<string, ShallowRef<Binding | null>>();

export function trackerBinding(workspace: string, refresh = false): ShallowRef<Binding | null> {
  const known = bindings.get(workspace);
  if (known && !refresh) return known;
  const target = known ?? shallowRef<Binding | null>(null);
  bindings.set(workspace, target);
  void call({ Tracker: { call_json: JSON.stringify({ op: 'binding' }), agent: null, workspace } })
    .then((reply) => {
      if ('Hub' in reply) target.value = (JSON.parse(reply.Hub.json) as { binding: Binding | null }).binding;
    })
    .catch(() => undefined);
  return target;
}

export function issueUrl(binding: Binding | null, key: string): string | null {
  if (!binding) return null;
  const { kind, project, host } = binding.tracker;
  const base = host ? (host.startsWith('http://') ? host : `https://${host}`) : null;
  if (kind === 'jira') return base && /^[A-Z][A-Z0-9_]*-\d+$/.test(key) ? `${base}/browse/${key}` : null;
  const match = /^(.*)#(\d+)$/.exec(key);
  if (!match) return null;
  const path = match[1] || project;
  if (kind === 'github') return `https://github.com/${path}/issues/${match[2]}`;
  return base ? `${base}/${path}/-/issues/${match[2]}` : null;
}
