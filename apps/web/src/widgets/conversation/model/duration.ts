import { t } from '../../../shared/lib/i18n/i18n';

const MINUTE = 60;

export function durationLabel(seconds: number): string {
  if (seconds < MINUTE) return t('chat.seconds', { count: seconds });
  const minutes = Math.floor(seconds / MINUTE);
  if (minutes >= 60) return t('chat.hours', { hours: Math.floor(minutes / 60), minutes: minutes % 60 });
  return t('chat.minutes', { minutes, seconds: seconds % MINUTE });
}
