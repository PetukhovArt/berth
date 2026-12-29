import assert from 'node:assert/strict';
import { test } from 'node:test';
import { removeState } from '../apps/web/src/widgets/factory-panel/model/blueprintRemoval.ts';

test('removing a report source keeps approval mandatory and never broadens event scope', () => {
  const condition = { stage: 'author', field: 'status', in: ['done'] };
  const graph = {
    states: [{ id: 'work' }, { id: 'review' }, { id: 'approval' }],
    'x-execution': { profile: 'lite', start: 'work' },
    stages: [
      { id: 'author', state: 'work' },
      { id: 'check', state: 'review', inputs: ['ticket', 'author'], readers: ['author'],
        'x-collector': { independent_of: 'author' },
        exits: [{ to: 'work', when: { ...condition } }, { to: 'approval', 'x-berth': { on_exhausted: 'work' } }] },
    ],
    gates: [{ state: 'approval', shows: ['author', 'check'], skip: condition, approve: 'work', reject: 'review' }],
    events: [
      { on: 'ticket.taken', to: 'triage' },
      { on: 'mr.returned', in: ['work'], to: 'review' },
      { on: 'mr.merged', in: ['work', 'approval'], to: 'work' },
      { on: 'mr.review_requested', stage: 'author' },
    ],
  };
  removeState(graph, 'work', 'work');
  assert.deepEqual(graph.states.map(s => s.id), ['review', 'approval']);
  assert.deepEqual(graph.stages.map(s => s.id), ['check']);
  assert.deepEqual(graph.stages[0].inputs, ['ticket']);
  assert.deepEqual(graph.stages[0].readers, []);
  assert.equal(graph.stages[0]['x-collector'].independent_of, undefined);
  assert.equal(graph.stages[0].exits[0].to, '');
  assert.equal(graph.stages[0].exits[0].when.field, '');
  assert.equal(graph.stages[0].exits[1]['x-berth'].on_exhausted, undefined);
  assert.deepEqual(graph.gates, [{ state: 'approval', shows: ['check'], approve: '', reject: 'review' }]);
  assert.equal(graph['x-execution'], undefined);
  assert.deepEqual(graph.events, [
    { on: 'ticket.taken', to: '' },
    { on: 'mr.merged', in: ['approval'], to: '' },
    { on: 'mr.review_requested', stage: '' },
  ]);
});
