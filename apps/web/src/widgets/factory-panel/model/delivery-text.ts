import { useI18n, type MessageKey } from '../../../shared/lib/i18n/i18n';
import { failedStages, type HubDelivery, type Ratio } from './analytics';

const MINUTE_MS = 60 * 1000;
const HOUR_MS = 60 * MINUTE_MS;

const GAPS = {
  not_recorded: 'factory.results.gaps.notRecorded',
  session_unobservable: 'factory.results.gaps.sessionUnobservable',
  actor_unknown: 'factory.results.gaps.actorUnknown',
  not_merged: 'factory.results.gaps.notMerged',
  merge_not_observable: 'factory.results.gaps.mergeNotObservable',
  no_role_reports: 'factory.results.gaps.noRoleReports',
  role_report_missing: 'factory.results.gaps.roleReportMissing',
  role_unfinished: 'factory.results.gaps.roleUnfinished',
  role_ambiguous: 'factory.results.gaps.roleAmbiguous',
  no_state_history: 'factory.results.gaps.noStateHistory',
} as const satisfies Record<string, MessageKey>;

const isKnownGap = (code: string): code is keyof typeof GAPS => Object.hasOwn(GAPS, code);

const { t, formatNumber } = useI18n();

export function formatDuration(ms: number): string {
  const [unit, size] = ms < MINUTE_MS ? (['second', 1000] as const) : ms < HOUR_MS ? (['minute', MINUTE_MS] as const) : ms < 48 * HOUR_MS ? (['hour', HOUR_MS] as const) : (['day', 24 * HOUR_MS] as const);
  return formatNumber(ms / size, { style: 'unit', unit, unitDisplay: 'short', maximumFractionDigits: ms < HOUR_MS ? 0 : 1 });
}

type Rounding = 'floor' | 'ceil' | 'round';

export function perMergeText(value: number, rounding: Rounding): string {
  const step = value > 0 ? 10 ** (Math.floor(Math.log10(value)) - 1) : 1;
  return formatNumber(Number((Math[rounding](Number((value / step).toFixed(6))) * step).toFixed(6)), { maximumSignificantDigits: 2 });
}

export function shareText(value: number, rounding: Rounding): string {
  return formatNumber(Math[rounding](Number((value * 1000).toFixed(6))) / 1000, { style: 'percent', maximumFractionDigits: 1 });
}

export function ratioText(ratio: Ratio, beside: Ratio | null, format: (value: number, rounding: Rounding) => string): string {
  if (ratio.exact) {
    const value = format(ratio.low, 'round');
    return beside && !beside.exact ? t('factory.results.exactly', { value }) : value;
  }
  const low = format(ratio.low, 'floor');
  return ratio.high === null ? t('factory.results.atLeastValue', { value: low }) : t('factory.results.between', { low, high: format(ratio.high, 'ceil') });
}

export function gapText(code: string | null): string {
  if (code === null) return t('factory.results.gapUnnamed');
  return isKnownGap(code) ? t(GAPS[code]) : t('factory.results.gapCode', { code });
}

export function reasonsOf(delivery: HubDelivery): string {
  const failed = failedStages(delivery);
  const reasons = [
    delivery.interventions ? t('factory.results.interventionCount', { count: delivery.interventions }) : null,
    delivery.interventions === null && delivery.recorded_interventions ? t('factory.results.atLeast', { count: delivery.recorded_interventions }) : null,
    delivery.rework ? t('factory.results.reworkCount', { count: delivery.rework }) : null,
    failed ? t('factory.results.failedCount', { count: failed }) : null,
    delivery.interventions === null && !delivery.recorded_interventions ? t('factory.results.interventionsUnknown') : null,
  ].filter((reason) => reason !== null);
  if (delivery.merged_at === null) return reasons.join(', ');
  const verdict = delivery.first_pass === null ? 'factory.results.passUnknown' : delivery.first_pass ? 'factory.results.passYes' : 'factory.results.passNo';
  return [...reasons, t(verdict)].join(', ');
}
