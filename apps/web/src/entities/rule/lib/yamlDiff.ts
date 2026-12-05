export type DiffLine = { sign: ' ' | '-' | '+'; text: string };

const CONTEXT = 2;

function lines(text: string): string[] {
  const trimmed = text.replace(/\n+$/, '');
  return trimmed ? trimmed.split('\n') : [];
}

export function lineDiff(before: string, after: string): DiffLine[] {
  const a = lines(before);
  const b = lines(after);
  const common: number[][] = Array.from({ length: a.length + 1 }, () => Array.from({ length: b.length + 1 }, () => 0));
  for (let i = a.length - 1; i >= 0; i--) {
    for (let j = b.length - 1; j >= 0; j--) {
      const row = common[i] as number[];
      row[j] = a[i] === b[j] ? (common[i + 1]?.[j + 1] ?? 0) + 1 : Math.max(common[i + 1]?.[j] ?? 0, row[j + 1] ?? 0);
    }
  }
  const out: DiffLine[] = [];
  let i = 0;
  let j = 0;
  while (i < a.length || j < b.length) {
    if (i < a.length && j < b.length && a[i] === b[j]) {
      out.push({ sign: ' ', text: a[i] as string });
      i++;
      j++;
    } else if (i < a.length && (j >= b.length || (common[i + 1]?.[j] ?? 0) >= (common[i]?.[j + 1] ?? 0))) {
      out.push({ sign: '-', text: a[i] as string });
      i++;
    } else {
      out.push({ sign: '+', text: b[j] as string });
      j++;
    }
  }
  return out;
}

export function parseDiff(text: string): DiffLine[] {
  return lines(text).map((line) => {
    const sign = line[0];
    return { sign: sign === '-' || sign === '+' ? sign : ' ', text: line.slice(2) };
  });
}

export function changedOnly(diff: DiffLine[]): DiffLine[] {
  const near = (index: number) => diff.slice(Math.max(0, index - CONTEXT), index + CONTEXT + 1).some((line) => line.sign !== ' ');
  return diff.filter((line, index) => line.sign !== ' ' || near(index));
}
