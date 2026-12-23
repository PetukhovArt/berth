import { computed, shallowRef } from 'vue';

export const COLOR_ROLES = {
  'chat-bg': ['chat', 'surface'],
  'chat-text': ['chat', 'text'],
  'assistant-text': ['chat', 'text'],
  'message-bg': ['chat', 'surface-muted'],
  'message-text': ['chat', 'text'],
  'muted-text': ['chat', 'text-muted'],
  'subtle-text': ['chat', 'text-subtle'],
  link: ['chat', 'link'],
  composer: ['chat', 'surface'],
  'code-bg': ['chat', 'surface-muted'],
  'code-text': ['chat', 'text'],
  sidebar: ['interface', 'surface'],
  'sidebar-text': ['interface', 'text'],
  selected: ['interface', 'nav-active'],
  panel: ['interface', 'surface-raised'],
  border: ['interface', 'border-strong'],
  accent: ['interface', 'focus'],
  success: ['status', 'success'],
  warning: ['status', 'conflict'],
  error: ['status', 'danger'],
} as const;

export type ColorRole = keyof typeof COLOR_ROLES;
export type ThemeVariant = 'light' | 'dark';
export type Palette = Partial<Record<ColorRole, string>>;
export type SavedPalette = { version: 1; name: string; variants: Record<ThemeVariant, Palette> };
export const COLOR_ROLE_IDS = Object.keys(COLOR_ROLES).filter((key): key is ColorRole => Object.hasOwn(COLOR_ROLES, key));

const storeKey = 'berth.personalThemes.v1';
const DEFAULT_PALETTE: SavedPalette = { version: 1, name: '', variants: { light: {}, dark: {} } };
const PRESETS: readonly SavedPalette[] = [
  {
    version: 1,
    name: 'Midnight',
    variants: {
      dark: {
        'chat-bg': '#172231',
        'chat-text': '#e6edf9',
        'message-bg': '#273b57',
        'message-text': '#f4f7ff',
        'muted-text': '#afc1d8',
        composer: '#192535',
        'code-bg': '#1e2d45',
        sidebar: '#111b29',
        selected: '#253c58',
        accent: '#9cbcfb',
        link: '#b0c9ff',
      },
      light: {
        'chat-bg': '#f3f6fb',
        'chat-text': '#253551',
        'message-bg': '#dbe6fa',
        'message-text': '#162a4a',
        'code-bg': '#e5edf8',
        sidebar: '#eaf0f9',
        selected: '#d3e2f9',
        accent: '#3159a3',
        link: '#2855a2',
      },
    },
  },
  {
    version: 1,
    name: 'Paper',
    variants: {
      dark: {
        'chat-bg': '#211f1b',
        'chat-text': '#f4e9d8',
        'message-bg': '#393226',
        'message-text': '#f6eddd',
        'code-bg': '#2d271f',
        sidebar: '#1b1916',
        accent: '#ddb881',
        link: '#e9c78e',
      },
      light: {
        'chat-bg': '#faf5eb',
        'chat-text': '#302a25',
        'message-bg': '#eee1c8',
        'message-text': '#33291c',
        'code-bg': '#eae2d4',
        sidebar: '#f0e9db',
        'sidebar-text': '#33291c',
        selected: '#e7dac2',
        accent: '#865219',
        link: '#6d400e',
      },
    },
  },
];

const record = (value: unknown): value is Record<string, unknown> => typeof value === 'object' && value !== null && !Array.isArray(value);
export const hexColor = (value: unknown): value is `#${string}` => typeof value === 'string' && /^#[\da-f]{6}$/i.test(value);

function parsePalette(candidate: unknown): Palette | null {
  if (!record(candidate)) return null;
  const colors: Palette = {};
  for (const role of COLOR_ROLE_IDS) {
    if (!Object.hasOwn(candidate, role)) continue;
    const value = candidate[role];
    if (!hexColor(value)) return null;
    colors[role] = value.toLowerCase();
  }
  return colors;
}

export function parseSavedPalette(candidate: unknown): SavedPalette | null {
  if (!record(candidate) || candidate.version !== 1 || typeof candidate.name !== 'string' || !record(candidate.variants)) return null;
  const name = candidate.name.trim();
  if (!name || name.length > 40) return null;
  const light = parsePalette(candidate.variants.light);
  const dark = parsePalette(candidate.variants.dark);
  return light && dark ? { version: 1, name, variants: { light, dark } } : null;
}

type PaletteStore = { selected: string; saved: SavedPalette[] };

function stored(): PaletteStore {
  try {
    const raw = localStorage.getItem(storeKey);
    if (!raw || raw.length > 131_072) return { selected: '', saved: [] };
    const value: unknown = JSON.parse(raw);
    if (!record(value) || !Array.isArray(value.saved)) return { selected: '', saved: [] };
    const supported = value.saved
      .slice(0, 25)
      .flatMap((entry) => parseSavedPalette(entry) ?? [])
      .filter((entry) => !isBuiltInPalette(entry.name));
    const saved = [...new Map(supported.map((entry) => [entry.name.toLowerCase(), entry])).values()];
    return { selected: typeof value.selected === 'string' ? value.selected : '', saved };
  } catch {
    return { selected: '', saved: [] };
  }
}

const store = shallowRef(stored());
export const palettes = computed(() => [DEFAULT_PALETTE, ...PRESETS, ...store.value.saved]);
export const activePalette = computed(() => palettes.value.find((entry) => entry.name === store.value.selected) ?? DEFAULT_PALETTE);

function persist(next: PaletteStore): boolean {
  try {
    localStorage.setItem(storeKey, JSON.stringify(next));
    store.value = next;
    return true;
  } catch {
    return false;
  }
}

export function selectPalette(name: string): boolean {
  return palettes.value.some((entry) => entry.name === name) && persist({ ...store.value, selected: name });
}

export function isBuiltInPalette(name: string): boolean {
  return PRESETS.some((entry) => entry.name.toLowerCase() === name.toLowerCase());
}

export function savePalette(theme: SavedPalette): boolean {
  const valid = parseSavedPalette(theme);
  if (!valid || isBuiltInPalette(valid.name)) return false;
  const saved = store.value.saved.filter((entry) => entry.name.toLowerCase() !== valid.name.toLowerCase());
  return saved.length < 25 && persist({ selected: valid.name, saved: [...saved, valid] });
}

export function paletteVariables(colors: Palette): Record<string, string> {
  const variables: Record<string, string> = {};
  for (const key of COLOR_ROLE_IDS) {
    const value = colors[key];
    if (value) variables['--vr-theme-' + key] = value;
  }
  return variables;
}

export function applyPalette(root: HTMLElement, colors: Palette): void {
  for (const role of COLOR_ROLE_IDS) {
    const key = '--vr-theme-' + role;
    const value = colors[role];
    if (value) root.style.setProperty(key, value);
    else root.style.removeProperty(key);
  }
  root.toggleAttribute('data-custom-palette', COLOR_ROLE_IDS.some((role) => Boolean(colors[role])));
}

export function contrastRatio(a: string, b: string): number {
  const luminance = (hex: string) => [1, 3, 5]
    .map((offset) => Number.parseInt(hex.slice(offset, offset + 2), 16) / 255)
    .map((channel) => (channel <= 0.04045 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4))
    .reduce((sum, channel, index) => sum + channel * ([0.2126, 0.7152, 0.0722][index] ?? 0), 0);
  const x = luminance(a);
  const y = luminance(b);
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}
