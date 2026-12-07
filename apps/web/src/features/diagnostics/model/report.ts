import { shallowRef } from 'vue';
import { invoke } from '../../../bridge';

type DiagnosticsSource = 'app' | 'daemon' | 'daemon_log' | 'panic_log' | 'settings' | 'update_log';
export type DiagnosticsReport = { text: string; sources: { source: DiagnosticsSource; available: boolean }[] };

export const report = shallowRef<DiagnosticsReport | null>(null);
export const building = shallowRef(false);
export const buildError = shallowRef<string | null>(null);

export async function buildReport(): Promise<void> {
  building.value = true;
  buildError.value = null;
  try {
    report.value = await invoke<DiagnosticsReport>('diagnostics_build');
  } catch (error) {
    buildError.value = String(error);
  } finally {
    building.value = false;
  }
}

export const saveReport = (text: string) => invoke<string>('diagnostics_save', { text });

const NEW_ISSUE = 'https://github.com/PetukhovArt/berth/issues/new';
const URL_LIMIT = 8000;
const CUT_NOTE = '\nThe full report did not fit in the link. It is on the clipboard: paste it here in place of the part above.';

const issueUrl = (body: string) => `${NEW_ISSUE}?title=${encodeURIComponent('Diagnostics report')}&body=${encodeURIComponent(body)}`;
const fenced = (text: string) => `\`\`\`text\n${text}\n\`\`\``;

export function reportIssue(text: string): { url: string; full: boolean } {
  const url = issueUrl(fenced(text));
  if (url.length <= URL_LIMIT) return { url, full: true };
  const lines = text.split('\n');
  while (lines.length && issueUrl(fenced(lines.join('\n')) + CUT_NOTE).length > URL_LIMIT) lines.pop();
  return { url: issueUrl(fenced(lines.join('\n')) + CUT_NOTE), full: false };
}
