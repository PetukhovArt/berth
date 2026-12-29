import assert from 'node:assert/strict';
import { test } from 'node:test';
import { approvePending, pendingApprovals } from '../apps/web/src/widgets/factory-panel/model/approvals.ts';

test('Approve all skips resolved and replaced versions, keeps new rules and refreshes after failure', async () => {
  const rule = id => ({ id, waiting: { version: 'v1', created_at: 1 } });
  let rules = ['done', 'replaced', 'accepted', 'failed'].map(rule);
  rules.push({ id: 'hidden', status: 'pending', waiting: null });
  const selected = pendingApprovals(rules);
  const sent = [];
  const acknowledged = [];
  let banner;
  await assert.rejects(approvePending(selected, acknowledged, async () => rules, async id => {
    sent.push(id);
    if (id === 'done') {
      rules = [rule('new'), ...rules.slice(1)];
      rules[1].waiting = { version: 'v2', created_at: 2 };
      throw new Error('resolved');
    }
    if (id === 'failed') throw new Error('disconnected');
  }, async () => {
    banner = pendingApprovals(rules, acknowledged).map(rule => rule.id);
  }, () => 'resolved'), /disconnected/);
  assert.deepEqual(sent, ['done', 'accepted', 'failed']);
  assert.deepEqual(banner, ['new', 'replaced', 'failed']);
});
