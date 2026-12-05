import { t } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';

const PERMISSION_KEYS: Record<string, PlainKey> = {
  'sessions.read': 'apps.permission.sessionsRead',
  'channels.read': 'apps.permission.channelsRead',
  'channels.post': 'apps.permission.channelsPost',
  'rules.read': 'apps.permission.rulesRead',
  'rules.write': 'apps.permission.rulesWrite',
};

export function mayText(permissions: readonly string[]): string {
  if (!permissions.length) return t('apps.mayNothing');
  const listed = permissions.map((key) => {
    const label = PERMISSION_KEYS[key];
    return label ? t(label) : key;
  });
  return t('apps.may', { list: listed.join(', ') });
}

export function scopeLabel(scope: string): string {
  if (scope.startsWith('workspace:')) return t('apps.scope.workspace', { id: scope.slice('workspace:'.length) });
  if (scope === 'personal' || scope === 'org' || scope === 'default') return t(`apps.scope.${scope}`);
  return scope;
}
