export const runnerInputs = ['ticket', 'decisions', 'answers', 'worktree', 'rules', 'mr'];
export type State = { id: string; kind: 'work' | 'human' | 'end'; description: string };
export type When = { stage?: string; field: string; in: string[] };
export type Exit = { when?: When; to?: string; ask?: boolean; stay?: boolean; post?: string; rounds?: number };
export type Stage = {
  id: string;
  state?: string;
  role: string;
  'x-berth'?: { agent?: { harness: string; model?: string; effort?: string } };
  report: string;
  description?: string;
  inputs: string[];
  readers?: string[];
  exits: Exit[];
};
export type Gate = { state: string; shows: string[]; approve: string; reject: string; skip?: When; when?: When };
export const eventNames = ['ticket.taken', 'ticket.edited', 'ticket.closed', 'mr.returned', 'mr.review_requested', 'mr.merged'];
export type BlueprintEvent = { on: string; in?: string[]; to?: string; stage?: string; ask?: string };

export type Blueprint = {
  blueprint: number;
  name: string;
  session?: 'single' | 'per-stage';
  description?: string;
  states: State[];
  stages: Stage[];
  gates: Gate[];
  events: BlueprintEvent[];
};
