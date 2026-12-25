import { isDefaultAgentKind, type AgentKindDefault, type DefaultAgentKind, type SettingValues } from '../../../shared/config/settings/schema';

type Settings = Pick<SettingValues, 'sessions.default_profile' | 'sessions.profile_defaults' | 'sessions.default_kind' | 'sessions.default_model' | 'sessions.default_effort' | 'sessions.agent_kind_defaults'>;
type Choices = { model?: string | null; effort?: string | null };
type LaunchValues = { model: string | null; effort: string | null };
type FixedMode = 'definition' | 'factory' | 'rule' | 'resume' | 'router';
type Source = 'one-off' | 'profile' | 'agent-kind' | 'cli' | FixedMode;
type ResolvedDefaults = LaunchValues & { modelSource: Source; effortSource: Source };

type LaunchDefaultsRequest =
  | { mode: 'session'; kind: string | null; settings: Settings; oneOff?: Choices; profile?: Choices }
  | { mode: FixedMode; values: Choices };

type LaunchDefaultsConstraints = {
  effortsForModel?: (model: string | null) => readonly string[] | null;
  allows?: (values: Readonly<LaunchValues>) => boolean;
};

const optional = (value: string | null | undefined) => value?.trim() || null;

function compatibleEffort(value: string | null | undefined, choices: readonly string[] | null | undefined): string | null {
  const effort = optional(value);
  if (!effort || !choices) return effort;
  if (!choices.length) return null;
  if (choices.includes(effort)) return effort;
  const matches = [...new Set(choices.filter((choice) => choice.toLowerCase() === effort.toLowerCase()))];
  return matches.length === 1 ? matches[0] ?? null : null;
}

function agentKindDefaults(settings: Settings, kind: DefaultAgentKind): AgentKindDefault {
  return settings['sessions.agent_kind_defaults'][kind] ?? (kind === settings['sessions.default_kind']
    ? { model: settings['sessions.default_model'], effort: settings['sessions.default_effort'] }
    : {});
}

export function preferredProfileId(settings: Settings): string {
  return settings['sessions.default_profile'] || settings['sessions.default_kind'];
}

export function profileDefaults(settings: Settings, id: string): AgentKindDefault {
  const profiles = settings['sessions.profile_defaults'];
  if (Object.hasOwn(profiles, id)) return profiles[id] ?? {};
  return isDefaultAgentKind(id) ? agentKindDefaults(settings, id) : {};
}

export function resolveLaunchDefaults(request: LaunchDefaultsRequest, constraints?: LaunchDefaultsConstraints & { allows?: undefined }): ResolvedDefaults;
export function resolveLaunchDefaults(request: LaunchDefaultsRequest, constraints: LaunchDefaultsConstraints): ResolvedDefaults | null;
export function resolveLaunchDefaults(request: LaunchDefaultsRequest, constraints: LaunchDefaultsConstraints = {}): ResolvedDefaults | null {
  const resolved = request.mode === 'session'
    ? sessionDefaults(request, constraints)
    : fixedDefaults(request, constraints);
  return constraints.allows?.({ model: resolved.model, effort: resolved.effort }) === false ? null : resolved;
}

function fixedDefaults(request: Extract<LaunchDefaultsRequest, { mode: FixedMode }>, constraints: LaunchDefaultsConstraints): ResolvedDefaults {
  const model = optional(request.values.model);
  const efforts = model ? constraints.effortsForModel?.(model) : null;
  const effort = compatibleEffort(request.values.effort, efforts);
  return {
    model,
    effort,
    modelSource: model ? request.mode : 'cli',
    effortSource: effort ? request.mode : 'cli',
  };
}

function sessionDefaults(request: Extract<LaunchDefaultsRequest, { mode: 'session' }>, constraints: LaunchDefaultsConstraints): ResolvedDefaults {
  const id = request.kind;
  const configured = id ? profileDefaults(request.settings, id) : {};
  const source = id && Object.hasOwn(request.settings['sessions.profile_defaults'], id) ? 'profile' : 'agent-kind';
  const layers: { source: Source; choices?: Choices }[] = [
    { source: 'one-off', choices: request.oneOff },
    { source: 'profile', choices: request.profile },
    { source, choices: { model: optional(configured.model) ?? undefined, effort: optional(configured.effort) ?? undefined } },
  ];
  const modelLayer = layers.find(({ choices }) => choices?.model !== undefined);
  const model = optional(modelLayer?.choices?.model);
  const efforts = constraints.effortsForModel?.(model);
  const effortLayer = layers.find(({ choices }) => {
    if (choices?.effort === undefined) return false;
    if (choices.model !== undefined && optional(choices.model) !== model) return false;
    return !optional(choices.effort) || compatibleEffort(choices.effort, efforts) !== null;
  });
  const effort = compatibleEffort(effortLayer?.choices?.effort, efforts);
  return {
    model,
    effort,
    modelSource: model ? modelLayer?.source ?? 'cli' : 'cli',
    effortSource: effort ? effortLayer?.source ?? 'cli' : 'cli',
  };
}
