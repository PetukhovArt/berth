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
type WorkspaceBindings = { binding: Binding | null; projects?: Record<string, Binding> };

const bindings = new Map<string, ShallowRef<WorkspaceBindings | null>>();

export function trackerBinding(workspace: string, refresh = false): ShallowRef<WorkspaceBindings | null> {
  const known = bindings.get(workspace);
  if (known && !refresh) return known;
  const target = known ?? shallowRef<WorkspaceBindings | null>(null);
  bindings.set(workspace, target);
  void call({ Tracker: { call_json: JSON.stringify({ op: 'binding' }), agent: null, workspace } })
    .then((reply) => {
      if ('Hub' in reply) target.value = JSON.parse(reply.Hub.json) as WorkspaceBindings;
    })
    .catch(() => undefined);
  return target;
}

function bindingUrl(binding: Binding, key: string): string | null {
  const { kind, project, host } = binding.tracker;
  const base = host ? (/^https?:\/\//.test(host) ? host : `https://${host}`) : null;
  if (kind === 'jira') return base && /^[A-Z][A-Z0-9_]*-\d+$/.test(key) ? `${base}/browse/${key}` : null;
  const match = /^(.*)#(\d+)$/.exec(key);
  if (!match) return null;
  const path = match[1] || project;
  if (kind === 'github') return `https://github.com/${path}/issues/${match[2]}`;
  return base ? `${base}/${path}/-/issues/${match[2]}` : null;
}

function keyProject(key: string): string | null {
  const hash = /^(.*)#\d+$/.exec(key);
  if (hash) return hash[1] || null;
  const jira = /^([A-Z][A-Z0-9_]*)-\d+$/.exec(key);
  return jira?.[1] ?? null;
}

export function issueUrl(workspaceBindings: WorkspaceBindings | null, key: string): string | null {
  if (!workspaceBindings) return null;
  const prefix = keyProject(key);
  const candidates = [
    ...Object.values(workspaceBindings.projects ?? {}),
    ...(workspaceBindings.binding ? [workspaceBindings.binding] : []),
  ];
  const matched = prefix ? candidates.find((entry) => entry.tracker.project === prefix) : null;
  const chosen = matched ?? workspaceBindings.binding ?? (candidates.length === 1 ? candidates[0] : null);
  return chosen ? bindingUrl(chosen, key) : null;
}
