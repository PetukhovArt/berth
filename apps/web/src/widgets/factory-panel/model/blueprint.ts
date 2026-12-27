export const runnerInputs = ['ticket', 'decisions', 'answers', 'worktree', 'rules', 'mr'];
export type State = { id: string; kind: 'work' | 'human' | 'end'; description: string };
export type When = { stage?: string; field: string; in: string[] };
export type Assignment = { harness: string; model?: string; effort?: string; profile?: string };
export type Reviewer = Assignment & { role: string };
export type Exit = { 'x-berth'?: { on_exhausted?: string }; when?: When; to?: string; ask?: boolean; stay?: boolean; post?: string; rounds?: number };
export type Stage = {
  id: string;
  state?: string;
  role: string;
  'x-collector'?: { field: string; pass: string; revise: string; findings: string; optional: string; same_revision?: boolean; independent_of?: string };
  'x-berth'?: {
    agent?: Assignment;
    fallback?: Assignment;
    machine?: string;
    isolation?: 'host' | 'sandbox';
    reviewers?: Reviewer[];
  };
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
  'x-berth'?: { allow_skip?: boolean };
  'x-execution'?: { profile: 'lite' | 'full'; start: string };
  name: string;
  session?: 'single' | 'per-stage';
  description?: string;
  states: State[];
  stages: Stage[];
  gates: Gate[];
  events: BlueprintEvent[];
};
