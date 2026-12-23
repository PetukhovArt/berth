import { PREFIX_SCORE, wordScore } from '../../../shared/lib/fuzzy';

export type MatchTier = 0 | 1 | 2 | 3 | 4;

export const wordsOf = (query: string): string[] => query.toLowerCase().split(/\s+/).filter(Boolean);

function scoreOf(words: readonly string[], text: string): number | null {
  let total = 0;
  for (const word of words) {
    const score = wordScore(word, text);
    if (score === null) return null;
    total += score;
  }
  return total;
}

export function tierOf(words: readonly string[], query: string, title: string, key?: string): MatchTier {
  if (!words.length) return 0;
  const lowerTitle = title.toLowerCase();
  const lowerKey = key?.toLowerCase();
  if (lowerTitle === query || (lowerKey !== undefined && lowerKey === query)) return 4;
  if (lowerTitle.startsWith(query)) return 3;
  let allPrefix = true;
  for (const word of words) {
    const score = wordScore(word, lowerTitle);
    if (score === null) return 0;
    if (score < PREFIX_SCORE) allPrefix = false;
  }
  return allPrefix ? 2 : 1;
}

export type Rankable = { text: string; title: string; at: number; priority?: number; key?: string };

export type Ranked<T> = { item: T; tier: MatchTier; score: number; priority: number; at: number };

export function rank<T>(words: readonly string[], items: readonly T[], describe: (item: T) => Rankable): Ranked<T>[] {
  const query = words.join(' ');
  const scored: Ranked<T>[] = [];
  for (const item of items) {
    const { text, title, at, priority = 0, key } = describe(item);
    const total = scoreOf(words, text.toLowerCase());
    if (total === null) continue;
    const tier = tierOf(words, query, title, key);
    scored.push({ item, tier, score: total, priority, at });
  }
  return scored.sort((a, b) => b.tier - a.tier || b.score - a.score || b.priority - a.priority || b.at - a.at);
}
