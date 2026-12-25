import { AGENT_KIND_LABEL, isChat, isHarness, placeExternal, type AgentKind, type Entities, type ExternalSession, type OrphanedSession } from '../../../entities/session';
import { profileFamily } from '../../../shared/api/providers';

export type ResumeRow = {
  key: string;
  sessionId: string;
  kind: AgentKind;
  title: string;
  branch: string;
  model: string | null;
  updatedAt: number;
  openAgent: string | null;
  ownerAgent?: string;
  ownerWorktree?: string;
  provider?: string;
  chat?: boolean;
  canSwitchCodex?: boolean;
  workItem?: boolean;
};

const keyOf = (kind: AgentKind, id: string) => `${kind}:${id}`;
const titleOf = (title: string, id: string) => {
  const name = title.trim();
  return name === id || name === id.slice(0, 8) || name === 'HEAD' ? '' : name;
};
const folderOf = (path: string) => path.replace(/[\\/]+$/, '').split(/[\\/]/).at(-1) ?? '';
const branchOf = (branch: string | null, path: string) => !branch || branch === 'HEAD' ? folderOf(path) : branch;

export function projectResumeRows(projectId: string, entities: Entities, orphans: readonly OrphanedSession[], external: Iterable<ExternalSession>): ResumeRow[] {
  const ownerProjectBySession = new Map<string, { projectId: string; archived: boolean }>();
  for (const agent of entities.agents.values()) {
    if (!agent.session_id) continue;
    const worktree = entities.worktrees.get(agent.worktree_id);
    if (!worktree) continue;
    const existing = ownerProjectBySession.get(agent.session_id);
    if (!existing || (existing.archived && !agent.archived)) {
      ownerProjectBySession.set(agent.session_id, { projectId: worktree.project_id, archived: agent.archived });
    }
  }
  const ownedElsewhere = (sessionId: string) => {
    const owner = ownerProjectBySession.get(sessionId);
    return !!owner && owner.projectId !== projectId;
  };
  const rows = new Map<string, ResumeRow>();
  const externalByKey = new Map<string, ExternalSession>();
  for (const session of external) {
    if (!session.id || ownedElsewhere(session.id)) continue;
    const placement = placeExternal(session.cwd, entities);
    if (placement.kind === 'loose' || placement.projectId !== projectId) continue;
    const key = keyOf(session.harness, session.id);
    externalByKey.set(key, session);
    if (!session.running) {
      rows.set(key, {
        key, sessionId: session.id, kind: session.harness, title: titleOf(session.title, session.id),
        branch: branchOf(session.branch, session.cwd), model: null, updatedAt: session.updated_at, openAgent: null,
        ownerWorktree: placement.kind === 'worktree' ? placement.worktreeId : undefined,
      });
    }
  }
  for (const item of orphans) {
    if (item.project_id !== projectId || !isHarness(item.kind) || ownedElsewhere(item.session_id)) continue;
    const key = keyOf(item.kind, item.session_id);
    const session = externalByKey.get(key);
    if (session?.running) continue;
    const former = rows.get(key);
    const orphanTitle = titleOf(item.name, item.session_id);
    const externalTitle = former?.title ?? '';
    rows.set(key, {
      key, sessionId: item.session_id, kind: item.kind,
      title: item.from_transcript ? externalTitle || orphanTitle : orphanTitle || externalTitle,
      branch: branchOf(item.branch, item.worktree_path), model: null,
      updatedAt: Math.max(item.orphaned_at || item.created_at, session?.updated_at ?? 0), openAgent: null,
      ownerWorktree: former?.ownerWorktree, provider: item.acp_provider ?? undefined,
    });
  }
  for (const agent of entities.agents.values()) {
    const worktree = entities.worktrees.get(agent.worktree_id);
    if (!worktree || worktree.project_id !== projectId || !agent.session_id) continue;
    const provider = agent.acp_provider ?? agent.kind;
    const kind = profileFamily(provider) ?? (Object.hasOwn(AGENT_KIND_LABEL, provider) ? provider as AgentKind : agent.kind);
    const key = keyOf(kind, agent.session_id);
    const former = rows.get(key);
    if (former?.openAgent && former.openAgent !== agent.id) continue;
    rows.set(key, {
      key, sessionId: agent.session_id, kind, title: titleOf(agent.name, agent.session_id) || former?.title || '',
      branch: branchOf(worktree.branch, worktree.path), model: agent.model,
      updatedAt: Math.max(agent.status_changed_at, agent.ended_at, former?.updatedAt ?? 0),
      openAgent: agent.alive || !isHarness(agent.kind) ? agent.id : null,
      ownerAgent: agent.id,
      ownerWorktree: worktree.id,
      provider,
      chat: isChat(agent),
      canSwitchCodex: (provider === 'codex' || profileFamily(provider) === 'codex')
        && isChat(agent) && agent.alive && !agent.ended_at && !agent.archived && !agent.work_item,
      workItem: !!agent.work_item,
    });
  }
  return [...rows.values()].sort((a, b) => b.updatedAt - a.updatedAt || a.key.localeCompare(b.key));
}
