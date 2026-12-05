import { useI18n } from '../../../shared/lib/i18n/i18n';

export function useWhen() {
  const { formatDate, formatTime } = useI18n();
  return (ms: number): string => (new Date(ms).toDateString() === new Date().toDateString() ? formatTime(ms) : formatDate(ms, { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' }));
}
