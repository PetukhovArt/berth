import { profileFamily } from '../../../shared/api/providers';
import { t } from '../../../shared/lib/i18n/i18n';
import type { Assignment, Blueprint, Stage, State, When } from './blueprint';

function incomplete(when?: When) {
  return when && (!when.field.trim() || !when.in.some(value => value.trim()));
}

export function entryState(graph: Blueprint, profile: string) {
  const first = graph.events.find(event => event.on === 'ticket.taken')?.to;
  const execution = graph['x-execution'];
  if (graph.session === 'per-stage' || first !== 'triage') return first;
  if (execution?.profile === profile) return execution.start;
  return profile === 'lite' && graph.states.some(item => item.id === 'lite-plan') ? 'lite-plan' : first;
}

export function unreachable(graph: Blueprint, profile: string) {
  const start = entryState(graph, profile);
  const seen = new Set([start]);
  for (const event of graph.events) if (event.to && event.on !== 'ticket.taken') seen.add(event.to);
  for (const id of seen) {
    const gate = graph.gates.find(g => g.state === id);
    if (gate) {
      seen.add(gate.approve);
      seen.add(gate.reject);
    }
    const stage = graph.stages.find(s => s.state === id);
    for (const exit of stage?.exits ?? []) {
      if (exit.to) seen.add(exit.to);
      const fallback = exit['x-berth']?.on_exhausted;
      if (graph.session === 'per-stage' && fallback) seen.add(fallback);
    }
  }
  return graph.states.filter(s => !seen.has(s.id)).map(s => s.id);
}

export function sharedReviewer(graph: Blueprint) {
  if (graph.session !== 'per-stage') return;
  const same = (a: Assignment, b: Assignment) => a.harness === b.harness && a.profile === b.profile && a.model === b.model;
  for (const stage of graph.stages) {
    const hints = stage['x-berth'];
    const author = stage['x-collector']?.independent_of;
    if (!author || !hints || !stage.inputs.includes(author)) continue;
    const checks = hints.reviewers ?? (hints.agent ? [hints.agent] : []);
    if (graph.stages.some(source => {
      const agent = source['x-berth']?.agent;
      return agent && source.id === author && checks.some(reviewer => same(agent, reviewer));
    })) return stage.id;
  }
}

export function teamGate(graph: Blueprint, id: string, teamReview?: boolean) {
  return teamReview && graph.events.some(e => (e.on === 'mr.merged' || e.on === 'mr.returned') && e.in?.includes(id));
}

export function graphProblem(graph: Blueprint, teamReview?: boolean, machine?: string | null): string {
  if (!graph.events.some(event => event.on === 'ticket.taken' && event.to)) return t('factory.editor.intake');
  const states = new Set(graph.states.map(state => state.id));
  const deterministic = graph.session === 'per-stage';
  let sharedMachine: string | undefined;
  const paths = new Map<string, string[]>();
  for (const stage of graph.stages) {
    if (!/^[^:\s]+:[^:\s]+$/.test(stage.role) || !stage.report.trim()) return t('factory.editor.role', { name: stage.id });
    if (!stage.exits.length) return t('factory.editor.exit', { name: stage.id });
    const hints = stage['x-berth'];
    if (deterministic && hints?.reviewers?.some(r => !/^[^:\s]+:[^:\s]+$/.test(r.role))) return t('factory.editor.role', { name: stage.id });
    if (deterministic && hints) {
      const shared = stage.inputs.includes('worktree');
      if (hints.isolation && hints.isolation !== 'host') return t('factory.flow.sandboxConflict', { name: stage.id });
      if (machine && hints.machine && hints.machine !== machine) return t('factory.flow.machineConflict', { name: stage.id, machine });
      if (shared && hints.machine) {
        if (sharedMachine && sharedMachine !== hints.machine) return t('factory.flow.sameMachine');
        sharedMachine = hints.machine;
      }
      for (const agent of [hints.agent, hints.fallback, ...hints.reviewers ?? []]) {
        if (!agent?.profile) continue;
        if (profileFamily(agent.profile) !== agent.harness) return t('factory.flow.badAccount', { name: stage.id });
      }
    }
    const targets: string[] = [];
    for (const exit of stage.exits) {
      if (incomplete(exit.when)) return t('factory.editor.condition', { name: stage.id });
      if (exit.rounds != null && (!Number.isInteger(exit.rounds) || exit.rounds < 1 || exit.rounds > 4294967295)) return t('factory.editor.rounds', { name: stage.id });
      if (!exit.ask && !exit.stay && !states.has(exit.to ?? '')) return t('factory.editor.target', { name: stage.id });
      const fallback = exit['x-berth']?.on_exhausted;
      if (deterministic && fallback) {
        if (!states.has(fallback) || fallback === stage.state || fallback === exit.to) return t('factory.editor.target', { name: stage.id });
        targets.push(fallback);
      }
      if (deterministic && stage.state && exit.to === stage.state) return t('factory.flow.selfLoop', { name: stage.id });
      if (exit.to && !exit.rounds) targets.push(exit.to);
    }
    if (stage.state) paths.set(stage.state, targets);
  }
  for (const gate of graph.gates) {
    if (deterministic && !gate.shows.length) return t('factory.flow.needReport', { name: gate.state });
    if (deterministic && !teamGate(graph, gate.state, teamReview) && (gate.when || (gate.skip && graph['x-berth']?.allow_skip))) paths.set(gate.state, [gate.approve]);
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
    if (item.exits.some(exit => exit.to === id || exit['x-berth']?.on_exhausted === id || (stage && exit.when?.stage === stage)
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
    graph.stages.push({ id, state: id, role: source?.role ?? '', report: source?.report ?? '', 'x-collector': source?.['x-collector'], inputs: ['ticket'], exits: [] });
  } else if (kind === 'human') {
    graph.gates.push({ state: id, shows: [], approve: '', reject: '' });
  }
}
