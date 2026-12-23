import { ref } from 'vue';
import type { ChangeRequestRef } from '../api/connectors/api';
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

export function navigate(next: View): Promise<void> {
  return withViewTransition(() => {
    if (next.kind === 'settings' && view.value.kind !== 'settings') viewBeforeSettings.value = view.value;
    view.value = next;
  });
}

export function leaveSettings(): Promise<void> {
  const back = viewBeforeSettings.value;
  viewBeforeSettings.value = null;
  return navigate(back && back.kind !== 'settings' ? back : { kind: 'agents' });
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
