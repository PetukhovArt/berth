export type StepState = 'done' | 'skipped' | 'waiting' | 'failed' | 'pending' | 'not_reached' | 'unknown';
export type StepProgress = { path: string; state: StepState };
type RunEvent = { kind: string; at_ms: number };
export type RuleRun = {
  id: string;
  version: string;
  status: string;
  reason: string | null;
  workspace: string | null;
  created_at: number;
  updated_at: number;
  event: RunEvent | null;
  steps: StepProgress[];
};
export type RuleSkip = { event: string; reason: string; at: number };
export type DisabledBy = { id: string; name: string };
export type WaitingVersion = { version: string; agent: string; diff: string; created_at: number };
export type CanvasRule = {
  id: string;
  name: string;
  scope: string;
  status: string;
  version: string;
  owner: string;
  ast: unknown;
  created_at: number;
  updated_at: number;
  last_run_at: number | null;
  last_skip: RuleSkip | null;
  disabled_reason: string | null;
  next_run_at: number | null;
  disabled_by: DisabledBy | null;
  yaml: string;
  runs: RuleRun[];
  waiting: WaitingVersion | null;
};
export type OrgWorkspace = { id: string; name: string; slug: string };
export type OrgProject = { id: string; name: string; workspace: string | null };
export type WorkspaceLink = { provider: string; consumer: string; read: boolean; work: boolean };
export type RuleOrg = { workspaces: OrgWorkspace[]; projects: OrgProject[]; links: WorkspaceLink[] };
export type OrgChange =
  | { SaveWorkspace: { id: string | null; name: string; slug: string } }
  | { AssignProject: { project: string; workspace: string | null } }
  | { Link: { provider: string; consumer: string; read: boolean; work: boolean } }
  | { Unlink: { provider: string; consumer: string } }
  | { RemoveWorkspace: { id: string } }
  | { ClaimNamespace: { namespace: string } }
  | { ReleaseNamespace: { namespace: string } };
export type OrgProposal = { id: string; author: string; created_at: number; changes: OrgChange[] };
export type RuleCanvas = { org: RuleOrg; rules: CanvasRule[]; proposals: OrgProposal[] };
export type TeamCanvas = { url: string; canvas: RuleCanvas | null; error: string | null };
export type LocalWebhooks = { enabled: boolean; port: number; expose: boolean };
export type RuleCanvases = { personal: RuleCanvas | null; team: TeamCanvas | null; hubProjects: string[]; eventKinds: string[]; webhooks: LocalWebhooks | null };
export type RuleProblem = { node: string; field: string; message: string };
export type RuleCheck = { problems: RuleProblem[]; yaml: string; version: string };
export type RuleHub = 'personal' | 'team';
export type ShownRule = CanvasRule & { key: string; hub: RuleHub };
