import { profileFamily } from '../../../shared/api/providers';
import { isDefaultAgentKind, type AgentKindDefault, type DefaultAgentKind, type SettingValues } from '../../../shared/config/settings/schema';

type Settings = Pick<SettingValues, 'sessions.default_kind' | 'sessions.default_model' | 'sessions.default_effort' | 'sessions.agent_kind_defaults'>;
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

export function agentKindDefaults(settings: Settings, kind: DefaultAgentKind): AgentKindDefault {
  return settings['sessions.agent_kind_defaults'][kind] ?? (kind === settings['sessions.default_kind']
    ? { model: settings['sessions.default_model'], effort: settings['sessions.default_effort'] }
    : {});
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
  let effort = optional(request.values.effort);
  const efforts = model ? constraints.effortsForModel?.(model) : null;
  if (effort && efforts?.length && !efforts.includes(effort)) effort = null;
  return {
    model,
    effort,
    modelSource: model ? request.mode : 'cli',
    effortSource: effort ? request.mode : 'cli',
  };
}

function sessionDefaults(request: Extract<LaunchDefaultsRequest, { mode: 'session' }>, constraints: LaunchDefaultsConstraints): ResolvedDefaults {
  const kind = request.kind && (profileFamily(request.kind) ?? request.kind);
  const configured = kind && isDefaultAgentKind(kind) ? agentKindDefaults(request.settings, kind) : {};
  const layers: { source: Source; choices?: Choices }[] = [
    { source: 'one-off', choices: request.oneOff },
    { source: 'profile', choices: request.profile },
    { source: 'agent-kind', choices: { model: optional(configured.model) ?? undefined, effort: optional(configured.effort) ?? undefined } },
  ];
  const modelLayer = layers.find(({ choices }) => choices?.model !== undefined);
  const model = optional(modelLayer?.choices?.model);
  const efforts = constraints.effortsForModel?.(model);
  const effortLayer = layers.find(({ choices }) => {
    if (choices?.effort === undefined) return false;
    if (choices.model !== undefined && optional(choices.model) !== model) return false;
    const effort = optional(choices.effort);
    return !effort || !efforts?.length || efforts.includes(effort);
  });
  const effort = optional(effortLayer?.choices?.effort);
  return {
    model,
    effort,
    modelSource: model ? modelLayer?.source ?? 'cli' : 'cli',
    effortSource: effort ? effortLayer?.source ?? 'cli' : 'cli',
  };
}
