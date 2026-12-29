import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { addStage, blankBlueprint, setStart } from '../apps/web/src/widgets/factory-panel/model/blueprintPalette.ts';

test('Jig stages keep available report inputs and route intake by state in a new Blueprint', () => {
  const jig = JSON.parse(readFileSync(new URL('../crates/berth-core/tests/fixtures/jig-factory.blueprint.json', import.meta.url), 'utf8'));
  const graph = blankBlueprint();
  const plan = jig.stages.find(stage => stage.id === 'plan');
  const implement = jig.stages.find(stage => stage.id === 'implement');
  addStage(graph, plan);
  addStage(graph, implement);
  assert.equal(graph.session, 'per-stage');
  assert.deepEqual(graph.events, [{ on: 'ticket.taken', to: plan.state }]);
  assert.deepEqual(graph.stages[0].inputs, plan.inputs.filter(input => input !== 'triage'));
  assert.deepEqual(graph.stages[0].exits, []);
  assert.equal(graph.stages[1].role, implement.role);
  assert.equal(graph.stages[1].report, implement.report);
  assert.deepEqual(graph.stages[1].inputs, implement.inputs.filter(input => input !== 'verify'));
  const next = addStage(graph, plan);
  assert.notEqual(next, plan.state);
  setStart(graph, next);
  assert.deepEqual(graph.events, [{ on: 'ticket.taken', to: next }]);
  assert.ok(plan.exits.length);
});
