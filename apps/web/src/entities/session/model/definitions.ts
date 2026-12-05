import { shallowRef, type ShallowRef } from 'vue';
import { hostText } from '../../../shared/lib/i18n/hostText';
import { t } from '../../../shared/lib/i18n/i18n';
import { acknowledged, BerthCallError, call, onHubChanged } from './berth';

export const PERSONAL_SCOPE = 'personal';
export const ORG_SCOPE = 'org';
const WORKSPACE_PREFIX = 'workspace:';

export type AgentDefinition = {
  hub: string;
  scope: string;
  name: string;
  title: string | null;
  harness: string | null;
  model: string | null;
  effort: string | null;
  setup: string | null;
  version: string | null;
  error: string | null;
  unavailable: string | null;
};

export type DefinitionDraft = {
  v: 1;
  name: string;
  title?: string;
  scope: string;
  harness: string;
  model?: string;
  effort?: string;
  instructions?: { before?: string; after?: string };
};

type RecordedDefinition = { scope: string; name: string; version: string | null };

type Raw = Record<string, unknown>;
const record = (value: unknown): Raw | null => (typeof value === 'object' && value !== null && !Array.isArray(value) ? (value as Raw) : null);
const text = (value: unknown): string | null => (typeof value === 'string' && value ? value : null);

function parseDefinition(item: unknown): AgentDefinition[] {
  const raw = record(item);
  const scope = text(raw?.scope);
  const name = text(raw?.name);
  if (!raw || !scope || !name) return [];
  return [
    {
      hub: text(raw.hub) ?? '',
      scope,
      name,
      title: text(raw.title),
      harness: text(raw.harness),
      model: text(raw.model),
      effort: text(raw.effort),
      setup: text(raw.setup),
      version: text(raw.version),
      error: text(raw.error),
      unavailable: hostText(text(raw.unavailable)) ?? null,
    },
  ];
}

function hubJson(reply: Awaited<ReturnType<typeof call>>): unknown {
  if (!('Hub' in reply)) throw new BerthCallError(t('agents.errors.unexpectedReply', { reply: Object.keys(reply).join('') }));
  return JSON.parse(reply.Hub.json);
}

export async function listDefinitions(project: string | null): Promise<AgentDefinition[]> {
  const listed = hubJson(await call({ ListDefinitions: { project } }));
  return Array.isArray(listed) ? listed.flatMap(parseDefinition) : [];
}

export async function applyDefinition(draft: DefinitionDraft): Promise<void> {
  await call({ ApplyDefinition: { definition_json: JSON.stringify(draft), agent: null } });
}

type DefinitionStart = { worktree: string; name: string; definition: string; prompt: string | null; autoTitle: boolean };

export function startFromDefinition(start: DefinitionStart): ReturnType<typeof acknowledged> {
  return acknowledged({ CreateAgentFromDefinition: { worktree: start.worktree, name: start.name, definition: start.definition, prompt: start.prompt, auto_title: start.autoTitle } });
}

export const definitionRef = (definition: { scope: string; name: string }): string => `${definition.scope}/${definition.name}`;

export function recordedDefinition(recorded: string | null | undefined): RecordedDefinition | null {
  if (!recorded) return null;
  const at = recorded.lastIndexOf('@');
  const reference = at < 0 ? recorded : recorded.slice(0, at);
  const slash = reference.lastIndexOf('/');
  if (slash <= 0) return null;
  return { scope: reference.slice(0, slash), name: reference.slice(slash + 1), version: at < 0 ? null : recorded.slice(at + 1) || null };
}

export const workspaceOfScope = (scope: string): string | null => (scope.startsWith(WORKSPACE_PREFIX) ? scope.slice(WORKSPACE_PREFIX.length) : null);

export const shortDefinitionVersion =(version: string): string => version.slice(0, 6);

const known = shallowRef<readonly AgentDefinition[] | null>(null);
let knownStarted = false;
let inflight: Promise<void> | null = null;

function refreshKnown(): Promise<void> {
  inflight ??= listDefinitions(null)
    .then((list) => {
      known.value = list;
    })
    .catch(() => undefined)
    .finally(() => {
      inflight = null;
    });
  return inflight;
}

export function useKnownDefinitions(): ShallowRef<readonly AgentDefinition[] | null> {
  if (!knownStarted) {
    knownStarted = true;
    void refreshKnown();
    onHubChanged(() => void refreshKnown());
    window.addEventListener('focus', () => void refreshKnown());
  }
  return known;
}
