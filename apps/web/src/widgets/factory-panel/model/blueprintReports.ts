import type { Stage } from './blueprint';

export function reportOptions(stage: Stage | undefined, library: Stage[], reports: Stage[]) {
  const fields = new Map<string, Set<string>>();
  function add(field: string, values: string[]) {
    if (!field) return;
    const options = fields.get(field) ?? new Set<string>();
    for (const value of values) if (value) options.add(value);
    fields.set(field, options);
  }
  add('status', ['done', 'issues', 'blocked', 'question']);
  if (!stage) return fields;
  for (const stages of [library, reports]) for (const source of stages) {
    const collector = source['x-collector'];
    if (collector && source.report === stage.report) add(collector.field, [collector.pass, collector.revise]);
    for (const { when } of source.exits) {
      if (!when) continue;
      const owner = when.stage ? stages.find(item => item.id === when.stage) : source;
      if (owner?.report === stage.report) add(when.field, when.in);
    }
  }
  return fields;
}
