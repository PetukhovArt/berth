import assert from 'node:assert/strict';
import { test } from 'node:test';
import { changeLink } from '../apps/web/src/widgets/factory-panel/model/blueprintLinks.ts';

test('moving a limited exit preserves the condition, limit and independent fallback', () => {
  const exit = { to: 'b', when: { field: 'status', in: ['retry'] }, rounds: 2, 'x-berth': { on_exhausted: 'c' } };
  const graph = {
    session: 'per-stage', states: ['a', 'b', 'c', 'd'].map(id => ({ id })), gates: [],
    stages: [{ state: 'a', exits: [exit] }, { state: 'd', exits: [{ to: 'c' }] }],
  };
  const link = { source: 'a', sourceHandle: 'return', target: 'b', index: 0 };
  assert.equal(changeLink(graph, { ...link, target: 'c' }, link), undefined);
  changeLink(graph, { ...link, source: 'd', sourceHandle: 'out' }, link)();
  assert.deepEqual(graph.stages[0].exits, []);
  assert.deepEqual(graph.stages[1].exits, [exit, { to: 'c' }]);
  const moved = { ...link, source: 'd' };
  const fallback = { ...moved, sourceHandle: 'fallback-0', target: 'c' };
  changeLink(graph, null, fallback)();
  changeLink(graph, { ...fallback, target: 'a' })();
  changeLink(graph, null, moved)();
  changeLink(graph, { ...moved, target: 'c' })();
  assert.deepEqual(graph.stages[1].exits[0], { ...exit, to: 'c', 'x-berth': { on_exhausted: 'a' } });
});

test('moving a gate branch leaves the other branch intact and refuses occupied outputs', () => {
  const gate = { state: 'gate', approve: 'a', reject: 'b' };
  const graph = { states: [{ id: 'a' }, { id: 'b' }], stages: [], gates: [gate] };
  const reject = { source: 'gate', sourceHandle: 'return', target: 'b' };
  const approve = { source: 'gate', sourceHandle: 'out', target: 'a' };
  assert.equal(changeLink(graph, { ...approve, target: 'b' }, reject), undefined);
  changeLink(graph, null, approve)();
  changeLink(graph, { ...approve, target: 'b' }, reject)();
  changeLink(graph, { ...reject, target: 'a' })();
  assert.deepEqual(gate, { state: 'gate', approve: 'b', reject: 'a' });
});
