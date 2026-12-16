import { AGENT_KIND_LABEL, isHarness, placeExternal, type AgentKind, type Entities, type ExternalSession, type OrphanedSession } from '../../../entities/session';

export type ResumeRow = {
  key: string;
  sessionId: string;
  kind: AgentKind;
  title: string;
  branch: string;
  model: string | null;
  updatedAt: number;
  openAgent: string | null;
  claudeProfile?: string;
};

const keyOf = (kind: AgentKind, id: string) => `${kind}:${id}`;
const titleOf = (title: string, id: string) => {
  const name = title.trim();
  return name === id || name === id.slice(0, 8) || name === 'HEAD' ? '' : name;
};
const folderOf = (path: string) => path.replace(/[\\/]+$/, '').split(/[\\/]/).at(-1) ?? '';
const branchOf = (branch: string | null, path: string) => !branch || branch === 'HEAD' ? folderOf(path) : branch;

export function projectResumeRows(projectId: string, entities: Entities, orphans: readonly OrphanedSession[], external: Iterable<ExternalSession>): ResumeRow[] {
  const rows = new Map<string, ResumeRow>();
  const externalByKey = new Map<string, ExternalSession>();
  for (const session of external) {
    if (!session.id) continue;
    const placement = placeExternal(session.cwd, entities);
    if (placement.kind === 'loose' || placement.projectId !== projectId) continue;
    const key = keyOf(session.harness, session.id);
    externalByKey.set(key, session);
    if (!session.running) {
      rows.set(key, {
        key, sessionId: session.id, kind: session.harness, title: titleOf(session.title, session.id),
        branch: branchOf(session.branch, session.cwd), model: null, updatedAt: session.updated_at, openAgent: null,
      });
    }
  }
  for (const item of orphans) {
    if (item.project_id !== projectId || !isHarness(item.kind)) continue;
    const key = keyOf(item.kind, item.session_id);
    const session = externalByKey.get(key);
    if (session?.running) continue;
    rows.set(key, {
      key, sessionId: item.session_id, kind: item.kind,
      title: titleOf(item.name, item.session_id) || rows.get(key)?.title || '',
      branch: branchOf(item.branch, item.worktree_path), model: null,
      updatedAt: Math.max(item.orphaned_at || item.created_at, session?.updated_at ?? 0), openAgent: null,
    });
  }
  for (const agent of entities.agents.values()) {
    const worktree = entities.worktrees.get(agent.worktree_id);
    if (!worktree || worktree.project_id !== projectId || !agent.session_id) continue;
    const kind = agent.acp_provider && Object.hasOwn(AGENT_KIND_LABEL, agent.acp_provider) ? agent.acp_provider as AgentKind : agent.kind;
    const key = keyOf(kind, agent.session_id);
    const former = rows.get(key);
    if (former?.openAgent && former.openAgent !== agent.id) continue;
    rows.set(key, {
      key, sessionId: agent.session_id, kind, title: titleOf(agent.name, agent.session_id) || former?.title || '',
      branch: branchOf(worktree.branch, worktree.path), model: agent.model,
      updatedAt: Math.max(agent.status_changed_at, agent.ended_at, former?.updatedAt ?? 0),
      openAgent: agent.alive || !isHarness(agent.kind) ? agent.id : null,
      claudeProfile: kind === 'claude' ? agent.acp_provider ?? 'claude' : undefined,
    });
  }
  return [...rows.values()].sort((a, b) => b.updatedAt - a.updatedAt || a.key.localeCompare(b.key));
}
