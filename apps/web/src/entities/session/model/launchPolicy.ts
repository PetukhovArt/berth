import { isOfferedProvider, type Provider } from '../../../shared/api/providers';
import { t } from '../../../shared/lib/i18n/i18n';

type Reason = 'missing' | 'disabled' | 'archived' | 'unsupported' | 'missingExecutable' | 'restricted';
export type LaunchResolution =
  | { mode: 'chat'; provider: Provider }
  | { mode: 'unavailable'; name: string; reason: Reason };

export function resolveLaunchChoice(preferred: string, rows: readonly Provider[], eligible: readonly Provider[]): LaunchResolution {
  const provider = rows.find((row) => row.id === preferred && row.acp) ?? rows.find((row) => row.id === preferred);
  if (!provider) return { mode: 'unavailable', name: preferred, reason: 'missing' };
  const name = provider.name;
  if (provider.archived) return { mode: 'unavailable', name, reason: 'archived' };
  if (!provider.enabled) return { mode: 'unavailable', name, reason: 'disabled' };
  if (!provider.acp || !isOfferedProvider(provider)) return { mode: 'unavailable', name, reason: 'unsupported' };
  if (provider.found === false) return { mode: 'unavailable', name, reason: 'missingExecutable' };
  if (!eligible.some((row) => row.id === preferred && row.acp)) return { mode: 'unavailable', name, reason: 'restricted' };
  return { mode: 'chat', provider };
}

export function describeLaunchUnavailability(resolved: Extract<LaunchResolution, { mode: 'unavailable' }>): string {
  return t('agents.newSession.profileUnavailable', {
    name: resolved.name,
    reason: t(`agents.newSession.profileUnavailableReasons.${resolved.reason}`),
  });
}
