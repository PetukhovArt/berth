import { runnerInputs, type Blueprint, type Stage } from './blueprint.ts';

export function blankBlueprint(): Blueprint {
  return { blueprint: 1, name: 'custom', session: 'per-stage', states: [], stages: [], gates: [], events: [] };
}

export function setStart(graph: Blueprint, id: string) {
  const event = graph.events.find(item => item.on === 'ticket.taken');
  if (event) event.to = id;
  else graph.events.push({ on: 'ticket.taken', to: id });
}

export function startIfMissing(graph: Blueprint, id: string) {
  if (!graph.events.some(event => event.on === 'ticket.taken' && event.to)) setStart(graph, id);
}

export function uniqueId(graph: Blueprint, base: string) {
  const taken = new Set([...graph.states, ...graph.stages].map(item => item.id.toLowerCase().replace(/[^a-z0-9]/g, '_')));
  let id = base;
  for (let i = 2; taken.has(id.replaceAll('-', '_')); i++) id = base + '-' + i;
  return id;
}

export function addStage(graph: Blueprint, source: Stage) {
  const state = uniqueId(graph, source.state || source.id);
  const id = uniqueId(graph, source.id);
  const available = new Set(graph.stages.filter(stage => !stage.readers || stage.readers.includes(id)).map(stage => stage.id));
  const inputs = source.inputs.filter(input => runnerInputs.includes(input) || available.has(input));
  const collector = source['x-collector'] && { ...source['x-collector'] };
  if (collector?.independent_of && !inputs.includes(collector.independent_of)) delete collector.independent_of;
  graph.states.push({ id: state, kind: 'work', description: source.description ?? '' });
  graph.stages.push({ id, state, role: source.role, report: source.report, inputs, exits: [], 'x-collector': collector });
  startIfMissing(graph, state);
  return state;
}
