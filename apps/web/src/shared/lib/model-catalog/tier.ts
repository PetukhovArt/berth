import families from './families.json';

export type ModelTier = 'max' | 'pro' | 'balanced' | 'fast';

export function tierOfModel(value: string, label: string, description?: string | null): ModelTier | null {
  const source = value === 'default' ? description ?? label : `${value} ${label}`;
  const words = source.toLowerCase().split(/[^a-z0-9]+/);
  if (words.includes('orchestrator')) return null;
  const key = words.find((word): word is keyof typeof families => Object.hasOwn(families, word));
  if (key) return families[key].tier as ModelTier;
  if (words.includes('grok')) return words.includes('heavy') ? 'max' : words.includes('fast') ? 'fast' : 'pro';
  return null;
}
