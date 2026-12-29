import { describeError, unarchiveAgent, useBerth, useSessionDock, type SessionNode } from '../../../entities/session';
import { openReview, numberLabel } from '../../../entities/merge-request';
import { openIssue } from '../../../entities/jira-issue';
import type { WorkNode } from './tree';

export async function openEndedSession(session: SessionNode): Promise<void> {
  await unarchiveAgent(session.id);
  useSessionDock().openWhenListed(session.ref);
}

export function openLeaf(node: WorkNode, split = false): void {
  const data = node.data;
  const sessions = useSessionDock();
  if (node.kind === 'session' && data?.session) sessions.openSession(data.session, undefined, false, split);
  else if (node.kind === 'ended-session' && data?.session) {
    void openEndedSession(data.session).catch((error) => {
      const berth = useBerth();
      if (berth) berth.error.value = describeError(error);
    });
  } else if (data?.external) sessions.openExternal(data.external, split);
  else if (data?.item) openReview(data.item, `${numberLabel(data.item)} ${data.item.title}`, split);
  else if (data?.issue) openIssue(data.issue.connector, data.issue.key, split);
}
