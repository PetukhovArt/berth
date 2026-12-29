import type { Blueprint } from './blueprint';

export function removeState(graph: Blueprint, id: string, start?: string) {
  const report = graph.stages.find(stage => stage.state === id)?.id;
  graph.states = graph.states.filter(state => state.id !== id);
  graph.stages = graph.stages.filter(stage => stage.state !== id);
  graph.gates = graph.gates.filter(gate => gate.state !== id);
  for (const stage of graph.stages) {
    if (report) {
      stage.inputs = stage.inputs.filter(input => input !== report);
      if (stage.readers) stage.readers = stage.readers.filter(reader => reader !== report);
      const collector = stage['x-collector'];
      if (collector?.independent_of === report) delete collector.independent_of;
    }
    for (const exit of stage.exits) {
      if (exit.to === id) exit.to = '';
      if (exit['x-berth']?.on_exhausted === id) delete exit['x-berth'].on_exhausted;
      if (report && exit.when?.stage === report) {
        delete exit.when.stage;
        exit.when.field = '';
      }
    }
  }
  for (const gate of graph.gates) {
    if (gate.approve === id) gate.approve = '';
    if (gate.reject === id) gate.reject = '';
    if (!report) continue;
    gate.shows = gate.shows.filter(item => item !== report);
    if (gate.when?.stage === report) delete gate.when;
    if (gate.skip?.stage === report) delete gate.skip;
  }
  const execution = graph['x-execution'];
  if (execution?.start === id) delete graph['x-execution'];
  graph.events = graph.events.filter(event => {
    if (event.in?.includes(id)) {
      event.in = event.in.filter(state => state !== id);
      if (!event.in.length) return false;
    }
    if (event.to === id || (start === id && event.on === 'ticket.taken')) event.to = '';
    if (report && event.stage === report) event.stage = '';
    return true;
  });
}
