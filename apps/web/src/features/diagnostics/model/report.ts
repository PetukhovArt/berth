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
