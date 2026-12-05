import type { RuleProblem } from '../../../entities/rule';

export type PlacedProblems = { at: (field: string) => string[]; rest: string[] };

const under = (field: string, prefix: string) => field === prefix || field.startsWith(`${prefix}.`) || field.startsWith(`${prefix}[`);

export function placeProblems(problems: readonly RuleProblem[], fields: readonly string[]): PlacedProblems {
  const byField = new Map<string, string[]>();
  const rest: string[] = [];
  for (const problem of problems) {
    const owner = fields.filter((field) => under(problem.field, field)).sort((a, b) => b.length - a.length)[0];
    if (owner === undefined) rest.push(problem.message);
    else byField.set(owner, [...(byField.get(owner) ?? []), problem.message]);
  }
  return { at: (field) => byField.get(field) ?? [], rest };
}

export function problemCounts(problems: readonly RuleProblem[]): Map<string, number> {
  const counts = new Map<string, number>();
  for (const problem of problems) counts.set(problem.node, (counts.get(problem.node) ?? 0) + 1);
  return counts;
}
