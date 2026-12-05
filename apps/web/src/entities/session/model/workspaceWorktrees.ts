import { computed, effectScope, shallowRef, watch, type ComputedRef } from 'vue';
import { BerthCallError, call, useBerth } from './berth';
import { t } from '../../../shared/lib/i18n/i18n';

type EntryMode = 'write' | 'read';
export type WorkspaceWorktreeEntry = { project: string; name: string; mode: EntryMode; worktree: string | null; path: string; base: string | null; head: string | null; dirty: boolean };
export type WorkspaceWorktree = { id: string; workspace: string; branch: string; dir: string; entries: WorkspaceWorktreeEntry[] };
export type RefreshedProject = { name: string; head: string | null; moved: boolean; dirty: boolean; error: string | null };

type Raw = Record<string, unknown>;
const record = (value: unknown): Raw | null => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : null);
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const text = (value: unknown): string => (typeof value === 'string' ? value : '');
const optional = (value: unknown): string | null => (typeof value === 'string' ? value : null);

function parseEntry(item: unknown): WorkspaceWorktreeEntry[] {
  const raw = record(item);
  if (!raw || typeof raw.project !== 'string' || (raw.mode !== 'write' && raw.mode !== 'read')) return [];
  return [{ project: raw.project, name: text(raw.name), mode: raw.mode, worktree: optional(raw.worktree), path: text(raw.path), base: optional(raw.base), head: optional(raw.head), dirty: raw.dirty === true }];
}

function parseList(json: string): WorkspaceWorktree[] {
  return list(record(JSON.parse(json))?.workspace_worktrees).flatMap((item): WorkspaceWorktree[] => {
    const raw = record(item);
    if (!raw || typeof raw.id !== 'string') return [];
    return [{ id: raw.id, workspace: text(raw.workspace), branch: text(raw.branch), dir: text(raw.dir), entries: list(raw.entries).flatMap(parseEntry) }];
  });
}

async function hubJson(request: Parameters<typeof call>[0]): Promise<string> {
  const reply = await call(request);
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return reply.Hub.json;
}

const listed = shallowRef<readonly WorkspaceWorktree[]>([]);
let generation = 0;
let started = false;

export async function refreshWorkspaceWorktrees(): Promise<void> {
  const mine = ++generation;
  const next = await hubJson({ ListWorkspaceWorktrees: {} })
    .then(parseList)
    .catch(() => null);
  if (mine === generation && next) listed.value = next;
}

function start(): void {
  const berth = useBerth();
  if (started || !berth) return;
  started = true;
  effectScope(true).run(() =>
    watch(
      () => [...berth.entities.value.worktrees.keys()].sort().join(','),
      () => void refreshWorkspaceWorktrees(),
      { immediate: true },
    ),
  );
}

export function useWorkspaceWorktrees(): ComputedRef<readonly WorkspaceWorktree[]> {
  start();
  return computed(() => listed.value);
}

export function primaryWrite(folder: WorkspaceWorktree): WorkspaceWorktreeEntry | undefined {
  return folder.entries.find((entry) => entry.mode === 'write');
}

export function folderOfWorktree(folders: readonly WorkspaceWorktree[], worktreeId: string): WorkspaceWorktree | undefined {
  return folders.find((folder) => folder.entries.some((entry) => entry.worktree === worktreeId));
}

export async function makeWritable(folder: string, project: string): Promise<string[]> {
  const json = await hubJson({ SetWorkspaceWorktreeEntry: { agent: null, workspace_worktree: folder, project, write: true } });
  await refreshWorkspaceWorktrees();
  return list(record(JSON.parse(json))?.warnings).map(text).filter(Boolean);
}

export async function refreshReadProjects(folder: string): Promise<RefreshedProject[]> {
  const json = await hubJson({ RefreshWorkspaceWorktree: { agent: null, workspace_worktree: folder } });
  await refreshWorkspaceWorktrees();
  return list(record(JSON.parse(json))?.projects).flatMap((item): RefreshedProject[] => {
    const raw = record(item);
    return raw ? [{ name: text(raw.name), head: optional(raw.head), moved: raw.moved === true, dirty: raw.dirty === true, error: optional(raw.error) }] : [];
  });
}
