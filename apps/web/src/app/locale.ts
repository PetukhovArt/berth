import { setHostDecoder } from '../bridge';
import { bindLocale, bindTimeFormat, type Locale, type TimeFormat } from '../shared/lib/i18n/i18n';
import { localizeHost } from '../shared/lib/i18n/hostText';
import { useSettings } from '../shared/config/settings/store';

const TIME_FORMATS = new Set<TimeFormat>(['system', '24h', '12h', 'iso_utc']);

function toTimeFormat(raw: unknown): TimeFormat {
  return typeof raw === 'string' && TIME_FORMATS.has(raw as TimeFormat) ? (raw as TimeFormat) : 'system';
}

export function initLocale(): () => void {
  const settings = useSettings();
  bindLocale({
    read: (): Locale => ((settings.values.value as Record<string, unknown>)['ui.language'] === 'ru' ? 'ru' : 'en'),
    write: (next) => settings.set('ui.language', next),
  });
  bindTimeFormat(() => toTimeFormat((settings.values.value as Record<string, unknown>)['ui.time_format']));
  setHostDecoder(localizeHost);
  return () => undefined;
}

export function initBrowserLocale(): void {
  const locale: Locale = navigator.language.toLowerCase().startsWith('ru') ? 'ru' : 'en';
  bindLocale({ read: () => locale, write: () => undefined });
  setHostDecoder(localizeHost);
}
