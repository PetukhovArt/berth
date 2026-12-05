import { t } from '../../../shared/lib/i18n/i18n';
import type { AccessKind } from '../../../entities/session';

export function kindLabel(kind: AccessKind): string {
  if (kind === 'personal') return t('access.kind.personal');
  if (kind === 'gateway') return t('access.kind.gateway');
  return t('access.kind.serviceAccount');
}
