import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import { test } from 'node:test';
import { useBlueprintHistory } from '../apps/web/src/widgets/factory-panel/model/blueprintHistory.ts';
import { changeLink } from '../apps/web/src/widgets/factory-panel/model/blueprintLinks.ts';
import { blankBlueprint } from '../apps/web/src/widgets/factory-panel/model/blueprintPalette.ts';

const { reactive, shallowReactive, nextTick } = createRequire(new URL('../apps/web/package.json', import.meta.url))('vue');

test('undo separates a gate link, report selection, drag and scratch, and branches after redo', async () => {
  const graph = reactive({
    name: 'review', ...blankBlueprint(), states: [{ id: 'gate' }, { id: 'implement' }],
    gates: [{ state: 'gate', reject: '', shows: [] }],
  });
  const positions = shallowReactive(new Map([['gate', { x: 1, y: 2 }]]));
  const history = useBlueprintHistory(() => graph, positions, () => 'gate');
  history.checkpoint();
  changeLink(graph, { source: 'gate', sourceHandle: 'return', target: 'implement' })();
  await nextTick();
  graph.gates[0].shows = ['implement'];
  await nextTick();
  history.undo();
  await nextTick();
  assert.equal(graph.gates[0].reject, 'implement');
  assert.deepEqual(graph.gates[0].shows, []);
  history.undo();
  await nextTick();
  assert.equal(graph.gates[0].reject, '');
  history.redo();
  await nextTick();
  positions.set('gate', { x: 5, y: 6 });
  await nextTick();
  assert.equal(history.canRedo.value, false);
  history.checkpoint();
  for (const key of Object.keys(graph)) Reflect.deleteProperty(graph, key);
  Object.assign(graph, blankBlueprint());
  positions.clear();
  await nextTick();
  history.undo();
  await nextTick();
  assert.deepEqual(positions.get('gate'), { x: 5, y: 6 });
  history.undo();
  await nextTick();
  assert.deepEqual(positions.get('gate'), { x: 1, y: 2 });
  assert.equal(graph.gates[0].reject, 'implement');
});

test('typing groups by focus and switching blueprints discards both directions', async () => {
  const form = reactive({ blueprint: blankBlueprint() });
  const history = useBlueprintHistory(() => form.blueprint, new Map(), () => 'project');
  const field = new EventTarget();
  for (const name of ['a', 'ab']) {
    history.input(field);
    form.blueprint.name = name;
    await nextTick();
  }
  history.blur();
  history.input(field);
  form.blueprint.name = 'abc';
  await nextTick();
  history.undo();
  await nextTick();
  assert.equal(form.blueprint.name, 'ab');
  history.undo();
  await nextTick();
  assert.equal(form.blueprint.name, 'custom');
  history.redo();
  await nextTick();
  assert.equal(form.blueprint.name, 'ab');
  form.blueprint = blankBlueprint();
  await nextTick();
  assert.equal(history.canUndo.value, false);
  assert.equal(history.canRedo.value, false);
});
