export type Turn = 'owner' | 'ci' | 'reviewer' | 'merge' | 'factory';

export type WorkIssue = {
  key: string;
  title: string;
  url: string;
  epic: boolean;
  parent: string | null;
  state: string | null;
  turn: Turn | null;
};

export type WorkMergeRequest = {
  key: string;
  label: string;
  title: string;
  url: string;
  branch: string;
  project: string;
  number: number;
  issues: string[];
  turn: Turn;
};

export type WorkMap = { issues: WorkIssue[]; mergeRequests: WorkMergeRequest[] };

type Wire = { issues?: WorkIssue[]; merge_requests?: WorkMergeRequest[] };

export const MAP_CALL = JSON.stringify({ op: 'map' });

export function parseWorkMap(json: string): WorkMap | null {
  try {
    const wire = JSON.parse(json) as Wire;
    if (!Array.isArray(wire.issues) || !Array.isArray(wire.merge_requests)) return null;
    return { issues: wire.issues, mergeRequests: wire.merge_requests };
  } catch {
    return null;
  }
}
