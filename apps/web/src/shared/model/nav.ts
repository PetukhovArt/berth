import { ref } from 'vue';
import type { ChangeRequestRef } from '../api/connectors/api';
import { CATEGORIES, SETTINGS, SETTING_KEYS, sectionMetaFor } from '../config/settings/schema';
import { withViewTransition } from '../ui/motion/motion';

export type View =
  | { kind: 'agents' }
  | { kind: 'reviews'; open?: ChangeRequestRef }
  | { kind: 'jira'; open?: { connector: string; key: string } }
  | { kind: 'confluence'; open?: { connector: string; id: string } }
  | { kind: 'settings' };

export const view = ref<View>({ kind: 'agents' });
export const requestedSettingsCategory = ref<string | null>(null);
export const requestedSettingsSection = ref<string | null>(null);

export const viewBeforeSettings = ref<View | null>(null);

const EXPLICIT_SECTION_CATEGORIES: Readonly<Record<string, string>> = {
  'factory-pre-review': 'factory',
  hub: 'team',
  machines: 'team',
  'model-access': 'team',
  proposals: 'team',
  startup: 'app',
  welcome: 'app',
  updates: 'app',
  ssh: 'remote',
  palette: 'appearance',
  layout: 'appearance',
  rates: 'sessions',
  keymap: 'keymap',
};

const DESKTOP_ONLY_CATEGORIES = new Set<string>(['terminal', 'keymap']);
const KNOWN_CATEGORIES = new Set<string>(CATEGORIES.map((entry) => entry.id));

const SECTION_CATEGORIES = (() => {
  const map = new Map<string, string>();
  for (const entry of CATEGORIES) {
    for (const section of sectionMetaFor(entry.id)) {
      if (!map.has(section.id)) map.set(section.id, entry.id);
    }
  }
  for (const key of SETTING_KEYS) {
    const def = SETTINGS[key];
    if (def.category === 'internal') continue;
    if ('section' in def && def.section && !map.has(def.section)) map.set(def.section, def.category);
  }
  for (const [sectionId, owner] of Object.entries(EXPLICIT_SECTION_CATEGORIES)) {
    map.set(sectionId, owner);
  }
  return map;
})();

function decodeHashPart(value: string): string {
  try {
    return decodeURIComponent(value).trim();
  } catch {
    return value.trim();
  }
}

export function categoryForSettingsSection(sectionId: string): string | null {
  if (KNOWN_CATEGORIES.has(sectionId)) return sectionId;
  return SECTION_CATEGORIES.get(sectionId) ?? null;
}

export function resolveSettingsHash(rawHash: string, includeDesktopOnly = true): { category: string; section: string | null } | null {
  const stripped = decodeHashPart(rawHash.replace(/^#/, ''));
  if (!stripped || stripped === 'main-content') return null;
  const slash = stripped.indexOf('/');
  if (slash !== -1) {
    const catPart = decodeHashPart(stripped.slice(0, slash));
    const secPart = decodeHashPart(stripped.slice(slash + 1));
    if (!KNOWN_CATEGORIES.has(catPart)) return null;
    if (!includeDesktopOnly && DESKTOP_ONLY_CATEGORIES.has(catPart)) return null;
    return { category: catPart, section: secPart || null };
  }
  if (KNOWN_CATEGORIES.has(stripped)) {
    if (!includeDesktopOnly && DESKTOP_ONLY_CATEGORIES.has(stripped)) return null;
    return { category: stripped, section: stripped };
  }
  const owner = SECTION_CATEGORIES.get(stripped);
  if (!owner) return null;
  if (!includeDesktopOnly && DESKTOP_ONLY_CATEGORIES.has(owner)) return null;
  return { category: owner, section: stripped };
}

const SETTINGS_HISTORY_KEY = 'berthView';
let historyBound = false;

function ensureHistoryListener(): void {
  if (historyBound || typeof window === 'undefined') return;
  historyBound = true;
  window.addEventListener('popstate', (event) => {
    if (view.value.kind !== 'settings') return;
    if ((event.state as Record<string, unknown> | null)?.[SETTINGS_HISTORY_KEY] === 'settings') return;
    void leaveSettings(true);
  });
}

export function navigate(next: View, fromPopstate = false): Promise<void> {
  if (typeof window !== 'undefined') {
    ensureHistoryListener();
    if (next.kind === 'settings' && view.value.kind !== 'settings' && !fromPopstate) {
      const current = (window.history.state && typeof window.history.state === 'object') ? window.history.state : {};
      window.history.pushState({ ...current, [SETTINGS_HISTORY_KEY]: 'settings' }, '', window.location.href);
    } else if (view.value.kind === 'settings' && next.kind !== 'settings') {
      const current = (window.history.state && typeof window.history.state === 'object') ? { ...window.history.state } : {};
      delete (current as Record<string, unknown>)[SETTINGS_HISTORY_KEY];
      const url = resolveSettingsHash(window.location.hash) ? `${window.location.pathname}${window.location.search}` : window.location.href;
      window.history.replaceState(current, '', url);
    }
  }
  return withViewTransition(() => {
    if (next.kind === 'settings' && view.value.kind !== 'settings') viewBeforeSettings.value = view.value;
    view.value = next;
  });
}

export function leaveSettings(fromPopstate = false): Promise<void> {
  if (!fromPopstate && typeof window !== 'undefined' && (window.history.state as Record<string, unknown> | null)?.[SETTINGS_HISTORY_KEY] === 'settings') {
    window.history.back();
    return Promise.resolve();
  }
  const back = viewBeforeSettings.value;
  viewBeforeSettings.value = null;
  return navigate(back && back.kind !== 'settings' ? back : { kind: 'agents' }, fromPopstate);
}

function parseSettingsTarget(target?: string, sectionId?: string): { category: string | null; section: string | null } {
  const cleanSection = sectionId?.replace(/^#/, '').trim() || null;
  if (!target) return { category: null, section: cleanSection };
  const stripped = target.replace(/^#/, '').trim();
  if (!stripped) return { category: null, section: cleanSection };
  const [rawCategory, hashPart] = stripped.split('#');
  const [pathCategory, pathSection] = (rawCategory ?? '').split('/');
  const category = pathCategory?.trim() || null;
  const section = cleanSection ?? (pathSection?.trim() || hashPart?.trim() || null);
  return { category, section };
}

export function openSettings(category?: string, sectionId?: string): void {
  const target = parseSettingsTarget(category, sectionId);
  requestedSettingsCategory.value = target.category;
  requestedSettingsSection.value = target.section;
  if (view.value.kind !== 'settings') void navigate({ kind: 'settings' });
}
