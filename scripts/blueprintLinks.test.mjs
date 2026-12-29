import assert from 'node:assert/strict';
import { test } from 'node:test';
import jig from '../crates/berth-core/tests/fixtures/jig-factory.blueprint.json' with { type: 'json' };
import { reportOptions } from '../apps/web/src/widgets/factory-panel/model/blueprintReports.ts';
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
  const moved = { ...link, source: 'd', sourceHandle: 'return-0' };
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

test('a new return precedes the default route and has its own exhaustion target', () => {
  const exits = [{ to: 'done' }];
  const graph = {
    session: 'per-stage', states: ['verify', 'fix', 'done', 'review'].map(id => ({ id })), gates: [],
    stages: [{ state: 'verify', exits }],
  };
  const branch = { source: 'verify', sourceHandle: 'return', target: 'fix' };
  const apply = changeLink(graph, branch);
  assert.ok(apply);
  assert.deepEqual(apply(), { source: 'verify', index: 0 });
  assert.equal(exits[0].rounds, 3);
  assert.ok(exits[0].when);
  changeLink(graph, { ...branch, sourceHandle: 'fallback-0', target: 'review' })();
  assert.equal(exits[0]['x-berth'].on_exhausted, 'review');
  assert.deepEqual(exits[1], { to: 'done' });
});

test('a copied stage offers outcomes from the matching Jig report even before its exits are drawn', () => {
  const verify = jig.stages.find(stage => stage.id === 'verify');
  const copy = { ...verify, id: 'check', exits: [] };
  const options = reportOptions(copy, jig.stages, [copy]);
  assert.deepEqual(options.get('verdict'), new Set(['FAIL', 'PASS', 'PASS+NOTES']));
  assert.ok(options.get('status').has('done'));
  assert.ok(!options.has('card'));
});
