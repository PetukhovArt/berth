export const roles = ['triage', 'plan', 'examine', 'implement', 'review', 'cross', 'env', 'verify'] as const;
export const colors = ['default', 'running', 'live', 'feedback', 'unseen'] as const;
type Color = typeof colors[number];
export type Role = typeof roles[number];
export type Profile = 'Lite' | 'Full';
export type Step = Role | `custom-${string}`;
export type NodeId = Step | 'intake' | 'human';
type Source = Exclude<NodeId, 'human'>;
type Target = Exclude<NodeId, 'intake'>;

export type Graph = {
  steps: Step[];
  next: Partial<Record<Source, Target>>;
  positions: Partial<Record<NodeId, { x: number; y: number }>>;
  colors: Partial<Record<Step, Color>>;
  names: Partial<Record<Step, string>>;
  sequence: number;
};

export function createGraph(profile: Profile): Graph {
  const steps: Role[] = profile === 'Lite'
    ? ['plan', 'implement', 'review', 'env', 'verify']
    : ['triage', 'plan', 'examine', 'implement', 'review', 'env', 'verify'];
  const next: Graph['next'] = {};
  const sources: Source[] = ['intake', ...steps];
  sources.forEach((source, i) => { next[source] = steps[i] ?? 'human'; });
  return { steps, next, positions: {}, colors: {}, names: {}, sequence: 0 };
}

export function route(graph: Graph) {
  const steps: Step[] = [];
  let node = graph.next.intake;
  while (node && node !== 'human' && graph.steps.includes(node) && !steps.includes(node)) {
    steps.push(node);
    node = graph.next[node];
  }
  return { steps, complete: node === 'human' && steps.length === graph.steps.length && steps.length > 0 };
}

export function connect(graph: Graph, from: string, to: string, previous?: string) {
  const source = from === 'intake' ? from : graph.steps.find(step => step === from);
  const target = to === 'human' ? to : graph.steps.find(step => step === to);
  if (!source || !target || source === target) return;
  const old = previous === 'intake' ? previous : graph.steps.find(step => step === previous);
  if (old) delete graph.next[old];
  graph.next[source] = target;
}

export function insertStep(graph: Graph, profile: Profile, role: Role | 'custom', after?: Step) {
  if (role !== 'custom' && graph.steps.includes(role)) return;
  const step = role === 'custom' ? `custom-${profile.toLowerCase()}-${++graph.sequence}` as const : role;
  const source = after ?? route(graph).steps.at(-1) ?? 'intake';
  const target = graph.next[source];
  graph.steps.push(step);
  graph.next[source] = step;
  if (target) graph.next[step] = target;
  return step;
}

export function removeStep(graph: Graph, step: Step) {
  graph.steps = graph.steps.filter(id => id !== step);
  for (const [source, target] of Object.entries(graph.next)) {
    if (target !== step) continue;
    const successor = graph.next[step];
    if (successor && successor !== source && successor !== step) connect(graph, source, successor);
    else delete graph.next[source as Source];
  }
  delete graph.next[step];
  delete graph.positions[step];
  delete graph.colors[step];
  delete graph.names[step];
}
