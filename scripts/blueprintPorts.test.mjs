import assert from 'node:assert/strict';
import { test } from 'node:test';
import { blueprintPorts, linkHandles } from '../apps/web/src/widgets/factory-panel/model/blueprintPorts.ts';

test('a shortcut over implement leaves both ends of each transition and the new exit accessible', () => {
  const layout = ['plan', 'implement', 'end'].map((id, i) => ({ id, position: { x: 280 * i, y: 0 } }));
  const edges = [
    { source: 'plan', target: 'implement', ...linkHandles('plan', false, 0) },
    { source: 'plan', target: 'end', ...linkHandles('plan', false, 1) },
    { source: 'implement', target: 'end', ...linkHandles('implement', false, 0) },
  ];
  const plan = blueprintPorts(layout[0], layout, edges, 'work', [{ to: 'implement' }, { to: 'end' }], []);
  const end = blueprintPorts(layout[2], layout, edges, 'end', [], []);
  assert.deepEqual(plan.top, ['out-1']);
  assert.deepEqual(end.top, ['in-plan-out-1']);
  assert.deepEqual(plan.outputs, ['out-0', 'out']);
  assert.deepEqual(end.inputs, ['in-implement-out-0', 'in']);
  layout[1].position.y = 140;
  const moved = blueprintPorts(layout[2], layout, edges, 'end', [], []);
  assert.deepEqual(moved.inputs, ['in-plan-out-1', 'in-implement-out-0', 'in']);
});
