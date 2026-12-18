export function rowLayout<T>(items: readonly T[], keyOf: (item: T) => string, heightOf: (key: string, item: T) => number, gap: number) {
  const starts = [0];
  const keys: string[] = [];
  const byKey = new Map<string, number>();
  let total = 0;
  for (const [i, item] of items.entries()) {
    const key = keyOf(item);
    keys.push(key);
    byKey.set(key, i);
    total += heightOf(key, item) + (i + 1 < items.length ? gap : 0);
    starts.push(total);
  }
  function at(offset: number) {
    let lo = 0;
    let hi = items.length;
    while (lo < hi) {
      const mid = (lo + hi) >>> 1;
      if (starts[mid + 1]! <= offset) lo = mid + 1;
      else hi = mid;
    }
    return lo;
  }
  return { starts, keys, byKey, at, total };
}
