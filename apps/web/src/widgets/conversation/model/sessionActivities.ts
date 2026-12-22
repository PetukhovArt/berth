import type { TranscriptMessage } from '../../../entities/session';

export type SessionActivity = Omit<NonNullable<TranscriptMessage['childActivity']>, 'output'> & { key: string };

export function sessionActivities(messages: readonly TranscriptMessage[], live: boolean): SessionActivity[] {
  if (!live) return [];
  const activities = new Map<string, SessionActivity>();
  for (const { key, childActivity, background_task_id } of messages) {
    if (background_task_id) {
      activities.set(key, { key, kind: 'background', title: background_task_id, state: 'running' });
      continue;
    }
    if (!childActivity) continue;
    const { kind, title, state, detail, demo } = childActivity;
    if (kind === 'background' && state === 'running' && !demo) {
      activities.set(key, { key, kind, title, state, detail });
    } else {
      activities.delete(key);
    }
  }
  return [...activities.values()];
}
