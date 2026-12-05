import { computed, effectScope, shallowRef, watch, type ComputedRef } from 'vue';
import { acknowledged, BerthCallError, call, describeError, onHubChanged, useBerth } from './berth';
import { t } from '../../../shared/lib/i18n/i18n';

const OPEN_KEY = 'berth.workspace.open';
const TEAM_PREFIX = 'team:';
const chosenWorkspace = shallowRef<string | null>(localStorage.getItem(OPEN_KEY));

watch(chosenWorkspace, (id) => (id ? localStorage.setItem(OPEN_KEY, id) : localStorage.removeItem(OPEN_KEY)));

type TeamWorkspace = { id: string; name: string };
type TeamOrg = { host: string; workspaces: TeamWorkspace[]; error: string | null };
type TeamScope = TeamWorkspace & { projects: ReadonlySet<string>; hubProjects: string[] };

type HubProject = { id: string; workspace: string | null };
type Checkout = { project: string; hub: string; hubProject: string };
type OrgReply = { url: string; org: TeamOrg; projects: HubProject[]; checkouts: Checkout[] };

type Raw = Record<string, unknown>;
const record = (value: unknown): Raw | null => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : null);
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown): string => (typeof value === 'string' ? value : '');

function hostOf(url: string): string {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
}

function parseOrg(json: string): OrgReply | null {
  const raw = record(JSON.parse(json));
  const team = record(raw?.team);
  if (!raw || !team) return null;
  const url = text(team.url);
  const org = record(team.org);
  const workspaces = list(org?.workspaces).flatMap((item): TeamWorkspace[] => {
    const w = record(item);
    return w && typeof w.id === 'string' ? [{ id: w.id, name: text(w.name) || w.id }] : [];
  });
  const projects = list(org?.projects).flatMap((item): HubProject[] => {
    const p = record(item);
    return p && typeof p.id === 'string' ? [{ id: p.id, workspace: typeof p.workspace === 'string' ? p.workspace : null }] : [];
  });
  const checkouts = list(raw.checkouts).flatMap((item): Checkout[] => {
    const c = record(item);
    return c && typeof c.project === 'string' && typeof c.hub === 'string' && typeof c.hub_project === 'string' ? [{ project: c.project, hub: c.hub, hubProject: c.hub_project }] : [];
  });
  const error = org ? null : text(team.error);
  return { url, org: { host: hostOf(url), workspaces: workspaces.sort((a, b) => a.name.localeCompare(b.name)), error }, projects, checkouts };
}

const orgReply = shallowRef<OrgReply | null>(null);
let orgGeneration = 0;
let orgStarted = false;

export async function refreshTeamOrg(): Promise<void> {
  const mine = ++orgGeneration;
  let next: OrgReply | null;
  try {
    const reply = await call({ GetOrg: {} });
    if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
    next = parseOrg(reply.Hub.json);
  } catch (failure) {
    const host = orgReply.value?.org.host;
    next = host && orgReply.value ? { ...orgReply.value, org: { host, workspaces: [], error: describeError(failure) }, projects: [], checkouts: [] } : null;
  }
  if (mine === orgGeneration) orgReply.value = next;
}

function startTeamOrg(): void {
  const berth = useBerth();
  if (orgStarted || !berth) return;
  orgStarted = true;
  onHubChanged(() => void refreshTeamOrg());
  effectScope(true).run(() =>
    watch(
      () => [...berth.entities.value.projects.keys()].sort().join(','),
      () => void refreshTeamOrg(),
      { immediate: true },
    ),
  );
}

export function useTeamOrg(): ComputedRef<TeamOrg | null> {
  startTeamOrg();
  return computed(() => orgReply.value?.org ?? null);
}

const teamScope = computed<TeamScope | null>(() => {
  const chosen = chosenWorkspace.value;
  const reply = orgReply.value;
  if (!chosen?.startsWith(TEAM_PREFIX) || !reply) return null;
  const id = chosen.slice(TEAM_PREFIX.length);
  const workspace = reply.org.workspaces.find((item) => item.id === id);
  if (!workspace) return null;
  const owned = new Set(reply.projects.filter((project) => project.workspace === id).map((project) => project.id));
  const mine = reply.checkouts.filter((checkout) => checkout.hub === reply.url && owned.has(checkout.hubProject));
  return { ...workspace, projects: new Set(mine.map((checkout) => checkout.project)), hubProjects: [...new Set(mine.map((checkout) => checkout.hubProject))].sort() };
});

export function useOpenTeamWorkspace(): ComputedRef<TeamScope | null> {
  startTeamOrg();
  return teamScope;
}

export function openTeamWorkspace(id: string): void {
  chosenWorkspace.value = TEAM_PREFIX + id;
}

export function useOpenWorkspace(): ComputedRef<string | null> {
  const berth = useBerth();
  return computed(() => {
    const id = chosenWorkspace.value;
    return id && berth?.entities.value.workspaces.has(id) ? id : null;
  });
}

export async function openWorkspace(id: string | null): Promise<void> {
  if (id) await acknowledged({ OpenWorkspace: { id } });
  chosenWorkspace.value = id;
}

export type NewProject = { path: string; name: string | null; createMissing: boolean };

export async function addWorkspace(name: string): Promise<void> {
  await acknowledged({ AddWorkspace: { name } });
}

export async function removeWorkspace(id: string): Promise<void> {
  await acknowledged({ RemoveWorkspace: { id } });
}

export async function renameWorkspace(id: string, name: string): Promise<void> {
  await acknowledged({ RenameWorkspace: { id, name } });
}

export async function addProject(workspace: string, project: NewProject): Promise<void> {
  await acknowledged({ OpenWorkspace: { id: workspace } });
  await acknowledged({ AddProject: { path: project.path, name: project.name, create_missing: project.createMissing } });
}

export async function removeProject(id: string): Promise<void> {
  await acknowledged({ RemoveProject: { id } });
}

export async function renameProject(id: string, name: string): Promise<void> {
  await acknowledged({ RenameProject: { id, name } });
}

export async function setProjectPins(order: string[]): Promise<void> {
  await acknowledged({ SetProjectPins: { order } });
}
