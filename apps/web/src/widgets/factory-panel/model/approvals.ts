import type { CanvasRule } from '../../../entities/rule';

type Rule = Pick<CanvasRule, 'id' | 'waiting'>;

export type Approval = { id: string; version: string; createdAt: number };

export function isWaiting(rule: Rule, approval: Approval) {
  return rule.id === approval.id && rule.waiting?.version === approval.version
    && rule.waiting.created_at === approval.createdAt;
}

export function pendingApprovals(rules: Rule[], sent: Approval[] = []) {
  return rules.flatMap(rule => {
    const { id, waiting } = rule;
    if (!waiting || sent.some(item => isWaiting(rule, item))) return [];
    return [{ id, version: waiting.version, createdAt: waiting.created_at }];
  });
}

export async function approvePending(
  selected: Approval[],
  sent: Approval[],
  read: () => Promise<Rule[]>,
  approve: (id: string) => Promise<void>,
  refresh: () => Promise<void>,
  notWaiting: (id: string) => string,
) {
  try {
    for (const item of selected) {
      if (!(await read()).some(rule => isWaiting(rule, item))) continue;
      try {
        await approve(item.id);
        sent.push(item);
      } catch (reason) {
        if (!(reason instanceof Error) || reason.message !== notWaiting(item.id) || (await read()).some(rule => isWaiting(rule, item))) throw reason;
      }
    }
  } finally {
    await refresh();
  }
}
