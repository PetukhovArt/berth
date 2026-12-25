import { computed, shallowRef, watch, type ComputedRef, type Ref, type ShallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { describeError, externalKey, isHarness, listProjectConversations, placeExternal, useBerth, useExternalSessions, type Entities, type Harness, type OrphanedSession } from '../../../entities/session';
import { profileFamily } from '../../../shared/api/providers';

export type ConversationChoice = {
  key: string;
  harness: Harness;
  id: string;
  title: string;
  checkout: string;
  branch: string;
  at: number;
  busy: string | null;
};

export type ProjectConversations = {
  choices: ComputedRef<ConversationChoice[]>;
  loading: ShallowRef<boolean>;
  error: ShallowRef<string | null>;
};

const normalize = (path: string) => path.replaceAll('\\', '/').replace(/\/+$/, '').toLowerCase();

function checkoutOf(entities: Entities, project: string, path: string, branch: string, live: boolean): string {
  const dir = normalize(path);
  for (const worktree of entities.worktrees.values()) {
    if (worktree.project_id !== project || normalize(worktree.path) !== dir) continue;
    return worktree.is_main ? `${worktree.branch} · ${t('agents.newSession.continueMain')}` : worktree.branch;
  }
  return live || !branch ? branch : t('agents.newSession.continueGone', { branch });
}

export function useProjectConversations(project: Ref<string | null>, active: Ref<boolean>): ProjectConversations {
  const berth = useBerth();
  const external = useExternalSessions();
  const listed = shallowRef<OrphanedSession[]>([]);
  const loading = shallowRef(false);
  const error = shallowRef<string | null>(null);
  let seq = 0;

  watch(
    [project, active],
    async ([id, on]) => {
      if (!id || !on) {
        loading.value = false;
        if (!id) listed.value = [];
        return;
      }
      const current = ++seq;
      listed.value = [];
      loading.value = true;
      error.value = null;
      try {
        const sessions = await listProjectConversations(id);
        if (current === seq) listed.value = sessions;
      } catch (e) {
        if (current === seq) {
          listed.value = [];
          error.value = describeError(e);
        }
      } finally {
        if (current === seq) loading.value = false;
      }
    },
    { immediate: true },
  );

  const choices = computed<ConversationChoice[]>(() => {
    const entities = berth?.entities.value;
    const id = project.value;
    if (!entities || !id) return [];
    const ownerBySession = new Map<string, { projectId: string; archived: boolean; alive: boolean }>();
    for (const agent of entities.agents.values()) {
      if (!agent.session_id) continue;
      const worktree = entities.worktrees.get(agent.worktree_id);
      if (!worktree) continue;
      const existing = ownerBySession.get(agent.session_id);
      if (
        !existing
        || (existing.archived && !agent.archived)
        || (existing.archived === agent.archived && !existing.alive && agent.alive)
      ) {
        ownerBySession.set(agent.session_id, { projectId: worktree.project_id, archived: agent.archived, alive: agent.alive });
      }
    }
    const ownedElsewhere = (sessionId: string) => {
      const owner = ownerBySession.get(sessionId);
      return !!owner && owner.projectId !== id;
    };
    const byId = new Map<string, ConversationChoice>();
    const put = (harness: Harness, sessionId: string, title: string, checkout: string, at: number, branch = '') => {
      const known = byId.get(sessionId);
      byId.set(sessionId, { key: externalKey({ harness, id: sessionId }), harness, id: sessionId, title: title || known?.title || sessionId.slice(0, 8), checkout: checkout || known?.checkout || '', branch: branch || known?.branch || '', at: Math.max(at, known?.at ?? 0), busy: known?.busy ?? null });
    };
    for (const record of listed.value) {
      if (record.project_id !== id || !isHarness(record.kind) || ownedElsewhere(record.session_id)) continue;
      put(record.kind, record.session_id, record.name, checkoutOf(entities, id, record.worktree_path, record.branch, record.live), record.orphaned_at || record.created_at, record.branch);
    }
    for (const session of external?.anyByKey.value.values() ?? []) {
      if (ownedElsewhere(session.id)) continue;
      const place = placeExternal(session.cwd, entities);
      if (place.kind === 'loose' || place.projectId !== id) continue;
      const worktree = place.kind === 'worktree' ? entities.worktrees.get(place.worktreeId) : undefined;
      const sessionBranch = session.branch?.trim() || '';
      const checkout = worktree && sessionBranch && sessionBranch !== worktree.branch
        ? (worktree.is_main ? `${sessionBranch} · ${t('agents.newSession.continueMain')}` : sessionBranch)
        : (worktree ? checkoutOf(entities, id, worktree.path, worktree.branch, true) : sessionBranch);
      put(session.harness, session.id, session.title, checkout, session.updated_at, sessionBranch);
    }
    const terminalNames = new Map([...entities.terminals.values()].map((terminal) => [`terminal:${terminal.id}`, terminal.name]));
    for (const agent of entities.agents.values()) {
      const provider = agent.acp_provider ?? agent.kind;
      const resolvedKind = profileFamily(provider) ?? agent.kind;
      if (!agent.session_id || !isHarness(resolvedKind)) continue;
      const worktree = entities.worktrees.get(agent.worktree_id);
      if (worktree?.project_id !== id) continue;
      put(resolvedKind, agent.session_id, agent.name, checkoutOf(entities, id, worktree.path, worktree.branch, true), Math.max(agent.status_changed_at, agent.ended_at));
      const choice = byId.get(agent.session_id);
      if (choice && agent.alive) choice.busy = t('agents.newSession.continueRunningIn', { name: agent.name });
    }
    for (const choice of byId.values()) {
      if (choice.busy) continue;
      const session = external?.anyByKey.value.get(choice.key);
      if (!session?.running) continue;
      const host = terminalNames.get(external?.terminalOf.value.get(choice.key) ?? '');
      choice.busy = host ? t('agents.newSession.continueRunningIn', { name: host }) : t('agents.newSession.continueRunningOutside');
    }
    return [...byId.values()].sort((a, b) => b.at - a.at);
  });

  return { choices, loading, error };
}
