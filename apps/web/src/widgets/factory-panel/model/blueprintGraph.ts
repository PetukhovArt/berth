import { t } from '../../../shared/lib/i18n/i18n';
import type { Blueprint, Stage, State, When } from './blueprint';

function incomplete(when?: When) {
  return when && (!when.field.trim() || !when.in.some(value => value.trim()));
}

export function graphProblem(graph: Blueprint): string {
  if (!graph.events.some(event => event.on === 'ticket.taken' && event.to)) return t('factory.editor.intake');
  const states = new Set(graph.states.map(state => state.id));
  const paths = new Map<string, string[]>();
  for (const stage of graph.stages) {
    if (!/^[^:\s]+:[^:\s]+$/.test(stage.role) || !stage.report.trim()) return t('factory.editor.role', { name: stage.id });
    if (!stage.exits.length) return t('factory.editor.exit', { name: stage.id });
    const targets: string[] = [];
    for (const exit of stage.exits) {
      if (incomplete(exit.when)) return t('factory.editor.condition', { name: stage.id });
      if (exit.rounds != null && (!Number.isInteger(exit.rounds) || exit.rounds < 1 || exit.rounds > 4294967295)) return t('factory.editor.rounds', { name: stage.id });
      if (!exit.ask && !exit.stay && !states.has(exit.to ?? '')) return t('factory.editor.target', { name: stage.id });
      if (exit.to && !exit.rounds) targets.push(exit.to);
    }
    if (stage.state) paths.set(stage.state, targets);
  }
  for (const gate of graph.gates) {
    if (incomplete(gate.skip ?? gate.when)) return t('factory.editor.condition', { name: gate.state });
    if (!states.has(gate.approve) || !states.has(gate.reject)) return t('factory.editor.target', { name: gate.state });
  }
  for (const event of graph.events) {
    if (!event.ask && !event.stage && !states.has(event.to ?? '')) return t('factory.editor.target', { name: event.on });
  }
  const visiting = new Set<string>();
  function cycle(id: string): string | undefined {
    if (visiting.has(id)) return id;
    visiting.add(id);
    for (const next of paths.get(id) ?? []) {
      const found = cycle(next);
      if (found) return found;
    }
    visiting.delete(id);
    paths.delete(id);
  }
  for (const id of paths.keys()) {
    const name = cycle(id);
    if (name) return t('factory.editor.cycle', { name });
  }
  return '';
}

export function referencedBy(graph: Blueprint, id: string) {
  const stage = graph.stages.find(item => item.state === id)?.id;
  for (const item of graph.stages) {
    if (item.state === id) continue;
    if (stage && (item.inputs.includes(stage) || item.readers?.includes(stage))) return item.id;
    if (item.exits.some(exit => exit.to === id || (stage && exit.when?.stage === stage)
      || (id === 'closed' && (exit.ask || exit.rounds)))) return item.id;
  }
  for (const gate of graph.gates) {
    if (gate.state === id) continue;
    if (gate.approve === id || gate.reject === id
      || (stage && (gate.shows.includes(stage) || gate.skip?.stage === stage || gate.when?.stage === stage))) return gate.state;
  }
  return graph.events.find(event => event.to === id || event.in?.includes(id) || (stage && event.stage === stage))?.on;
}

export function addState(graph: Blueprint, id: string, kind: State['kind'], source?: Stage) {
  graph.states.push({ id, kind, description: '' });
  if (kind === 'work') {
    graph.stages.push({ id, state: id, role: source?.role ?? '', report: source?.report ?? '', inputs: ['ticket'], exits: [] });
  } else if (kind === 'human') {
    graph.gates.push({ state: id, shows: [], approve: '', reject: '' });
  }
}
