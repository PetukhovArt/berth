const DATE_BUCKETS = ['today', 'yesterday', 'week', 'month', 'older'] as const;
type DateBucket = (typeof DATE_BUCKETS)[number];

const dayNumber = (date: Date) => Math.floor(Date.UTC(date.getFullYear(), date.getMonth(), date.getDate()) / 86_400_000);

export function bucketOf(time: number, now: Date): DateBucket {
  const days = dayNumber(now) - dayNumber(new Date(time));
  if (days <= 0) return 'today';
  if (days === 1) return 'yesterday';
  if (days <= 7) return 'week';
  if (days <= 30) return 'month';
  return 'older';
}
