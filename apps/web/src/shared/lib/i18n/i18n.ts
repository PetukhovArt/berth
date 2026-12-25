import { computed, shallowRef, watch } from 'vue';
import { chordText } from '../commands/keys';
import { hostPlatform } from '../platform';
import { en } from './en';
import { ru } from './ru';
import type { KeyPaths, Params, PluralEn, PluralKeyPaths, PluralRu } from './types';

export type Locale = 'en' | 'ru';
export type MessageKey = KeyPaths<typeof en>;
type PluralKey = PluralKeyPaths<typeof en>;
type Entry = string | PluralEn | PluralRu;

const CATALOGS: Record<Locale, unknown> = { en, ru };
const INTL_TAG: Record<Locale, string> = { en: 'en-US', ru: 'ru-RU' };

type LocaleSource = { read: () => Locale; write: (next: Locale) => void };

const fallback = shallowRef<Locale>('en');
const source = shallowRef<LocaleSource>({ read: () => fallback.value, write: (next) => (fallback.value = next) });

const locale = computed<Locale>(() => source.value.read());

export type TimeFormat = 'system' | '24h' | '12h' | 'iso_utc';

const timeFormatSource = shallowRef<(() => TimeFormat) | null>(null);
const timeFormat = computed<TimeFormat>(() => timeFormatSource.value?.() ?? 'system');

export function bindLocale(next: LocaleSource): void {
  source.value = next;
  applyLang(locale.value);
}

export function bindTimeFormat(read: () => TimeFormat): void {
  timeFormatSource.value = read;
}

function applyLang(value: Locale): void {
  if (typeof document !== 'undefined') document.documentElement.lang = value;
}

applyLang(locale.value);
watch(locale, applyLang);

function lookup(catalog: unknown, key: string): Entry | undefined {
  let node: unknown = catalog;
  for (const part of key.split('.')) {
    if (typeof node !== 'object' || node === null) return undefined;
    node = (node as Record<string, unknown>)[part];
  }
  return node as Entry | undefined;
}

function interpolate(source: string, params: Params | undefined): string {
  const template = source.replace(/\{key:([^}]+)\}/g, (_match, chord: string) => chordText(chord));
  if (!params) return template;
  return template.replace(/\{(\w+)\}/g, (match, name: string) => (name in params ? String(params[name]) : match));
}

export function t(key: Exclude<MessageKey, PluralKey>, params?: Params): string;
export function t(key: PluralKey, params: Params & { count: number }): string;
export function t(key: MessageKey, params?: Params): string {
  const active = locale.value;
  const entry = lookup(CATALOGS[active], key) ?? lookup(CATALOGS.en, key);
  if (entry === undefined) return key;
  if (typeof entry === 'string') return interpolate(entry, params);
  const forms = entry as Record<string, string>;
  const category = new Intl.PluralRules(INTL_TAG[active]).select(Number(params?.count ?? 0));
  return interpolate(forms[category] ?? forms.other ?? key, params);
}

const RELATIVE_UNITS: [Intl.RelativeTimeFormatUnit, number][] = [
  ['year', 31536000],
  ['month', 2592000],
  ['week', 604800],
  ['day', 86400],
  ['hour', 3600],
  ['minute', 60],
];

function toTime(value: Date | string | number): number {
  return value instanceof Date ? value.getTime() : typeof value === 'number' ? value : Date.parse(value);
}

function setLocale(next: Locale): void {
  source.value.write(next);
}

function formatRelative(value: Date | string | number, style: Intl.RelativeTimeFormatStyle = 'long'): string {
  const time = toTime(value);
  if (Number.isNaN(time)) return '';
  const seconds = Math.round((time - Date.now()) / 1000);
  const abs = Math.abs(seconds);
  if (abs < 45) return t('common.time.justNow');
  const format = new Intl.RelativeTimeFormat(INTL_TAG[locale.value], { numeric: 'auto', style });
  for (const [unit, size] of RELATIVE_UNITS) {
    if (abs >= size) return format.format(Math.round(seconds / size), unit);
  }
  return format.format(Math.round(seconds / 60), 'minute');
}

function systemHourCycle(): 'h23' | 'h12' | undefined {
  const host24 = hostPlatform.value.time24h;
  if (typeof host24 === 'boolean') return host24 ? 'h23' : 'h12';
  try {
    const cycle = new Intl.DateTimeFormat(undefined, { hour: 'numeric' }).resolvedOptions().hourCycle;
    if (cycle === 'h23' || cycle === 'h24') return 'h23';
    if (cycle === 'h12' || cycle === 'h11') return 'h12';
  } catch {
    return undefined;
  }
  return undefined;
}

function formatIsoUtc(ms: number, options: Intl.DateTimeFormatOptions): string {
  const date = new Date(ms);
  const pad = (value: number) => String(value).padStart(2, '0');
  const day = `${date.getUTCFullYear()}-${pad(date.getUTCMonth() + 1)}-${pad(date.getUTCDate())}`;
  const hasDate = Boolean(options.dateStyle || options.year || options.month || options.day || options.weekday);
  const hasTime = Boolean(options.timeStyle || options.hour || options.minute || options.second);
  const wantsSeconds = Boolean(options.second || (options.timeStyle && options.timeStyle !== 'short'));
  const clock = wantsSeconds
    ? `${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}:${pad(date.getUTCSeconds())}Z`
    : `${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}Z`;
  if (hasDate && hasTime) return `${day}T${clock}`;
  if (hasTime) return clock;
  return day;
}

function formatDate(value: Date | string | number, options: Intl.DateTimeFormatOptions = { dateStyle: 'medium', timeStyle: 'short' }): string {
  const time = toTime(value);
  if (Number.isNaN(time)) return typeof value === 'string' ? value : '';
  const mode = timeFormat.value;
  if (mode === 'iso_utc') return formatIsoUtc(time, options);
  const hasTime = Boolean(options.timeStyle || options.hour || options.minute || options.second);
  const cycle = hasTime ? (mode === '24h' ? 'h23' : mode === '12h' ? 'h12' : systemHourCycle()) : undefined;
  const resolvedOptions = cycle ? { ...options, hourCycle: cycle } : options;
  return new Intl.DateTimeFormat(INTL_TAG[locale.value], resolvedOptions).format(time);
}

function formatTime(value: Date | string | number): string {
  return formatDate(value, { hour: '2-digit', minute: '2-digit' });
}

export function compareText(a: string, b: string): number {
  return a.localeCompare(b, INTL_TAG[locale.value]);
}

function formatNumber(value: number, options?: Intl.NumberFormatOptions): string {
  return new Intl.NumberFormat(INTL_TAG[locale.value], options).format(value);
}

function formatBytes(bytes: number): string {
  const megabytes = bytes / (1024 * 1024);
  const gigabyte = megabytes >= 1024;
  return new Intl.NumberFormat(INTL_TAG[locale.value], {
    style: 'unit',
    unit: gigabyte ? 'gigabyte' : 'megabyte',
    unitDisplay: 'short',
    maximumFractionDigits: gigabyte ? 1 : 0,
  }).format(gigabyte ? megabytes / 1024 : megabytes);
}

const api = { t, locale, setLocale, formatRelative, formatDate, formatTime, formatNumber, formatBytes };

export function useI18n(): typeof api {
  return api;
}
