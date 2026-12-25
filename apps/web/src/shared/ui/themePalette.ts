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
  {
    version: 1,
    name: 'Obsidian',
    variants: {
      dark: {
        'chat-bg': '#0a0a0a',
        'chat-text': '#f5f5f5',
        'message-bg': '#171717',
        'message-text': '#f5f5f5',
        'muted-text': '#a3a3a3',
        'subtle-text': '#8c8c8c',
        composer: '#111111',
        'code-bg': '#141414',
        'code-text': '#f5f5f5',
        sidebar: '#050505',
        'sidebar-text': '#f1f3f7',
        panel: '#141414',
        border: '#2c2c2c',
        selected: '#1e293b',
        accent: '#346bf1',
        link: '#7aa2ff',
      },
      light: {
        'chat-bg': '#fcfcfc',
        'chat-text': '#27272a',
        'message-bg': '#f0f0f2',
        'message-text': '#18181b',
        'muted-text': '#595962',
        'subtle-text': '#686872',
        composer: '#ffffff',
        'code-bg': '#f4f4f5',
        'code-text': '#27272a',
        sidebar: '#f5f5f6',
        'sidebar-text': '#27272a',
        panel: '#ffffff',
        border: '#d4d4d8',
        selected: '#e4eafb',
        accent: '#1b4ed8',
        link: '#1b4ed8',
      },
    },
  },
  {
    version: 1,
    name: 'Grove',
    variants: {
      dark: {
        'chat-bg': '#17211d',
        'chat-text': '#e7f0eb',
        'message-bg': '#23332c',
        'message-text': '#eef6f1',
        'muted-text': '#a9c0b5',
        'subtle-text': '#95ae9f',
        composer: '#1a2621',
        'code-bg': '#1e2b25',
        'code-text': '#e7f0eb',
        sidebar: '#111916',
        'sidebar-text': '#e7f0eb',
        panel: '#1e2a24',
        border: '#33473e',
        selected: '#283f35',
        accent: '#4ade80',
        link: '#6ee7b7',
      },
      light: {
        'chat-bg': '#f3f8f5',
        'chat-text': '#1b2a22',
        'message-bg': '#dfece5',
        'message-text': '#14221b',
        'muted-text': '#455c50',
        'subtle-text': '#516a5c',
        composer: '#ffffff',
        'code-bg': '#e7f1eb',
        'code-text': '#1b2a22',
        sidebar: '#eaf2ed',
        'sidebar-text': '#1b2a22',
        panel: '#fbfdfc',
        border: '#c2d4ca',
        selected: '#d2e7dc',
        accent: '#176c47',
        link: '#146341',
      },
    },
  },
  {
    version: 1,
    name: 'Ocean',
    variants: {
      dark: {
        'chat-bg': '#102028',
        'chat-text': '#e4f2f7',
        'message-bg': '#1b3440',
        'message-text': '#eff8fb',
        'muted-text': '#9ec0cc',
        'subtle-text': '#8bb0be',
        composer: '#13252e',
        'code-bg': '#172d37',
        'code-text': '#e4f2f7',
        sidebar: '#0c181f',
        'sidebar-text': '#e4f2f7',
        panel: '#162a34',
        border: '#2a4754',
        selected: '#1f4150',
        accent: '#38bdf8',
        link: '#7dd3fc',
      },
      light: {
        'chat-bg': '#f2f8fa',
        'chat-text': '#162932',
        'message-bg': '#dcebf0',
        'message-text': '#0f2028',
        'muted-text': '#425e6a',
        'subtle-text': '#4c6976',
        composer: '#ffffff',
        'code-bg': '#e4f0f4',
        'code-text': '#162932',
        sidebar: '#e7f1f5',
        'sidebar-text': '#162932',
        panel: '#fafdfe',
        border: '#bad0d8',
        selected: '#cee4ec',
        accent: '#0c6480',
        link: '#0b5d78',
      },
    },
  },
  {
    version: 1,
    name: 'Ember',
    variants: {
      dark: {
        'chat-bg': '#201714',
        'chat-text': '#f6ebe5',
        'message-bg': '#35241e',
        'message-text': '#fbf1ec',
        'muted-text': '#cbb1a4',
        'subtle-text': '#b79c8e',
        composer: '#251b17',
        'code-bg': '#2c1f1a',
        'code-text': '#f6ebe5',
        sidebar: '#18110f',
        'sidebar-text': '#f6ebe5',
        panel: '#2b1f1a',
        border: '#4a342c',
        selected: '#432b22',
        accent: '#fb923c',
        link: '#fdba74',
      },
      light: {
        'chat-bg': '#fbf5f1',
        'chat-text': '#2e1f19',
        'message-bg': '#f1e0d5',
        'message-text': '#251813',
        'muted-text': '#684c40',
        'subtle-text': '#735548',
        composer: '#ffffff',
        'code-bg': '#f4e8e0',
        'code-text': '#2e1f19',
        sidebar: '#f3eae4',
        'sidebar-text': '#2e1f19',
        panel: '#fffcfa',
        border: '#dcc6b8',
        selected: '#ecd4c5',
        accent: '#a64112',
        link: '#99390c',
      },
    },
  },
  {
    version: 1,
    name: 'Iris',
    variants: {
      dark: {
        'chat-bg': '#1a1826',
        'chat-text': '#ece9fa',
        'message-bg': '#2b2740',
        'message-text': '#f4f2fd',
        'muted-text': '#b5aed6',
        'subtle-text': '#a29bc6',
        composer: '#1f1c2d',
        'code-bg': '#242136',
        'code-text': '#ece9fa',
        sidebar: '#13111c',
        'sidebar-text': '#ece9fa',
        panel: '#232033',
        border: '#3d3857',
        selected: '#342f4f',
        accent: '#a78bfa',
        link: '#c4b5fd',
      },
      light: {
        'chat-bg': '#f6f4fc',
        'chat-text': '#231e36',
        'message-bg': '#e6e0f6',
        'message-text': '#1b162d',
        'muted-text': '#544b73',
        'subtle-text': '#5d537d',
        composer: '#ffffff',
        'code-bg': '#ede9f8',
        'code-text': '#231e36',
        sidebar: '#eeeaf8',
        'sidebar-text': '#231e36',
        panel: '#fcfbfe',
        border: '#cfc7e6',
        selected: '#dfd6f4',
        accent: '#5b3bb8',
        link: '#5335ad',
      },
    },
  },
  {
    version: 1,
    name: 'Rose',
    variants: {
      dark: {
        'chat-bg': '#1f1822',
        'chat-text': '#f6ecf5',
        'message-bg': '#342437',
        'message-text': '#fbf3fa',
        'muted-text': '#c8b0c9',
        'subtle-text': '#b59cb6',
        composer: '#241b27',
        'code-bg': '#2b1f2e',
        'code-text': '#f6ecf5',
        sidebar: '#17111a',
        'sidebar-text': '#f6ecf5',
        panel: '#291e2c',
        border: '#48354c',
        selected: '#402945',
        accent: '#f472b6',
        link: '#f9a8d4',
      },
      light: {
        'chat-bg': '#fcf4f9',
        'chat-text': '#351b2d',
        'message-bg': '#f3dce9',
        'message-text': '#291222',
        'muted-text': '#6e455f',
        'subtle-text': '#784f69',
        composer: '#ffffff',
        'code-bg': '#f6e6f0',
        'code-text': '#351b2d',
        sidebar: '#f4e8f0',
        'sidebar-text': '#351b2d',
        panel: '#fffbfd',
        border: '#dfc0d4',
        selected: '#edd0e2',
        accent: '#a61e62',
        link: '#9b1a5b',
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

function readableInk(background: string | undefined, preferred: string | undefined, fallback?: string, minimum = 4.5): string | undefined {
  if (!background || (preferred && contrastRatio(background, preferred) >= minimum)) return preferred;
  if (fallback && contrastRatio(background, fallback) >= minimum) return fallback;
  return contrastRatio(background, '#ffffff') > contrastRatio(background, '#000000') ? '#ffffff' : '#000000';
}

function blend(base: string | undefined, ink: string | undefined, percent: number) {
  if (!base || !ink) return undefined;
  return '#' + [1, 3, 5].map((offset) => {
    const from = Number.parseInt(base.slice(offset, offset + 2), 16);
    const to = Number.parseInt(ink.slice(offset, offset + 2), 16);
    return Math.round(from + (to - from) * percent / 100).toString(16).padStart(2, '0');
  }).join('');
}

function applyShellPalette(root: HTMLElement, colors: Palette): void {
  const { style } = root;
  for (const token of ['canvas', 'surface', 'surface-muted', 'text', 'text-muted', 'text-subtle', 'focus', 'danger']) style.removeProperty('--vr-color-' + token);
  const stock = getComputedStyle(root);
  const stockColor = (token: string) => stock.getPropertyValue('--vr-color-' + token).trim();
  const canvas = colors['chat-bg'];
  const surface = colors.panel ?? canvas;
  const canvasBackground = canvas ?? stockColor('canvas');
  const text = canvas || colors['chat-text'] ? readableInk(canvasBackground, colors['chat-text']) : undefined;
  const blendInk = text ?? readableInk(surface, undefined);
  const panel = colors.panel ?? blend(canvas, blendInk, 6);
  const border = colors.border ?? blend(surface, blendInk, 22);
  const controlBorder = colors.border ?? blend(surface, blendInk, 50);
  const raised = colors.panel ?? blend(canvas, blendInk, 10);
  const hover = blend(surface, blendInk, 10);
  const selected = colors.selected ?? blend(surface, blendInk, 16);
  const muted = canvas || colors['muted-text'] ? readableInk(canvasBackground, colors['muted-text'] ?? blend(canvas, text, 76), text) : undefined;
  const subtle = canvas || colors['subtle-text'] ? readableInk(canvasBackground, colors['subtle-text'] ?? blend(canvas, text, 68), text) : undefined;
  const shellText = text ?? stockColor('text');
  const shellMuted = muted ?? stockColor('text-muted');
  const shellSubtle = subtle ?? stockColor('text-subtle');
  const focus = colors.accent ?? stockColor('focus');
  const tones = (background: string, preferred = shellText) => {
    const ink = readableInk(background, preferred);
    return {
      ink,
      muted: readableInk(background, shellMuted, blend(background, ink, 76)),
      subtle: readableInk(background, shellSubtle, blend(background, ink, 68)),
      focus: readableInk(background, focus, ink, 3),
    };
  };
  const surfaceTones = tones(surface ?? stockColor('surface'));
  const navTones = tones(colors.sidebar ?? surface ?? stockColor('surface'), colors['sidebar-text']);
  const mutedBackground = panel ?? stockColor('surface-muted');
  const panelTones = tones(mutedBackground);
  const panelChip = blend(mutedBackground, readableInk(panelTones.ink, undefined), 18);
  const danger = colors.error ?? stockColor('danger');
  const panelDangerInk = readableInk(mutedBackground, danger, blend(danger, panelTones.ink, 76));
  const panelDanger = blend(panelChip, danger, 12);
  const navSelected = colors.selected ?? blend(colors.sidebar, navTones.ink, 16) ?? selected;
  const groups: [string | undefined, ...string[]][] = [
    [canvas, 'color-page', 'color-canvas', 'color-surface-sunken'],
    [surface, 'color-surface', 'button-outline-surface'],
    [panel, 'color-surface-muted', 'button-outline-primary-surface'],
    [raised, 'color-surface-raised'],
    [hover, 'color-nav-hover', 'button-outline-hover-surface'],
    [navSelected, 'color-nav-active'],
    [selected, 'button-outline-active-surface'],
    [readableInk(colors.sidebar ?? canvas ?? (colors['sidebar-text'] && stockColor('canvas')), colors['sidebar-text'] ?? text), 'color-nav-text'],
    [navTones.ink, 'color-sidebar-text'],
    [navTones.muted, 'color-sidebar-muted', 'color-nav-muted'],
    [navTones.subtle, 'color-sidebar-subtle'],
    [surfaceTones.ink, 'color-surface-text'],
    [surfaceTones.muted, 'color-surface-fg-muted'],
    [surfaceTones.subtle, 'color-surface-fg-subtle'],
    [readableInk(navSelected, navTones.ink), 'color-nav-active-text'],
    [readableInk(selected, text), 'button-outline-active-text'],
    [readableInk(hover, text), 'button-outline-hover-text'],
    [panelTones.ink, 'color-surface-muted-text'],
    [panelTones.muted, 'color-surface-muted-detail'],
    [panelTones.focus, 'color-surface-muted-focus'],
    [panelChip, 'color-surface-muted-chip'],
    [panelDangerInk, 'color-surface-muted-danger'],
    [panelDanger, 'color-surface-error'],
    [readableInk(panelDanger, panelDangerInk, blend(danger, readableInk(panelDanger, undefined), 76)), 'color-surface-error-text'],
    [readableInk(raised, text), 'color-surface-raised-text'],
    [text, 'color-text'],
    [readableInk(surface, text), 'button-outline-text'],
    [muted, 'color-text-muted'],
    [subtle, 'color-text-subtle'],
    [border, 'color-border', 'button-outline-border'],
    [controlBorder, 'color-border-control', 'color-border-strong', 'button-outline-primary-border', 'button-outline-hover-border'],
    [colors.accent, 'color-accent'],
    [readableInk(canvasBackground, focus, text, 3), 'color-focus'],
    [navTones.focus, 'color-sidebar-focus'],
    [surfaceTones.focus, 'color-surface-focus'],
    [readableInk(colors.accent, undefined), 'color-accent-contrast'],
    [colors.link, 'color-link'],
    [colors.success, 'color-success'],
    [colors.warning, 'color-conflict'],
    [colors.error, 'color-danger'],
  ];
  const custom = Object.keys(colors).length > 0;
  for (const [value, ...tokens] of groups) {
    for (const token of tokens) {
      if (custom && value) style.setProperty('--vr-' + token, value);
      else style.removeProperty('--vr-' + token);
    }
  }
}
export function applyPalette(root: HTMLElement, colors: Palette): void {
  applyShellPalette(root, colors);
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
