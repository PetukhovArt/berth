import { computed, ref } from 'vue';
import { invoke, isDesktop } from '../../../bridge';
import { useSettings } from '../../../shared/config/settings/store';
import { info, openUpdate, refresh, restart, short } from './state';
import { checkRelease, installRelease, releaseStatus, releaseUpdates } from './release';

export type Latest = { state: 'checking' | 'unknown' | 'unavailable' | 'unchecked' } | { state: 'known'; text: string } | { state: 'failed'; error: string };
export type UpdateAction = 'apply' | 'prepare' | 'preparing' | 'check';

const appVersion = ref<string | null>(null);

const describe = (build: { commit: string; subject: string }) => `${short(build.commit)} ${build.subject}`;

export const unmanagedDevBuild = computed(() => import.meta.env.DEV && isDesktop && !releaseUpdates() && info.value !== null && !info.value.running);

export const currentVersion = computed<string | null>(() => {
  if (releaseUpdates()) return appVersion.value;
  const running = info.value?.running;
  return running ? describe(running) : null;
});

export const latestVersion = computed<Latest>(() => {
  if (releaseUpdates()) {
    const status = releaseStatus.value;
    if (status.state === 'failed') return { state: 'failed', error: status.error };
    if ('version' in status) return { state: 'known', text: status.version };
    if (status.state === 'upToDate') return appVersion.value ? { state: 'known', text: appVersion.value } : { state: 'unknown' };
    return status.state === 'checking' ? { state: 'checking' } : { state: 'unchecked' };
  }
  const state = info.value;
  if (!state) return { state: 'checking' };
  if (unmanagedDevBuild.value) return { state: 'unavailable' };
  if (state.headError) return { state: 'failed', error: state.headError };
  return state.head ? { state: 'known', text: describe(state.head) } : { state: 'unknown' };
});

export const updateAction = computed<UpdateAction | null>(() => {
  if (releaseUpdates()) {
    const state = releaseStatus.value.state;
    if (state === 'ready') return 'apply';
    if (state === 'checking' || state === 'downloading' || state === 'installing') return 'preparing';
    return 'check';
  }
  const state = info.value;
  if (!state?.running) return null;
  if (state.job?.state === 'running') return 'preparing';
  if (state.current && state.current.buildId !== state.running.buildId) return 'apply';
  const installed = state.current?.commit ?? state.running.commit;
  if (state.head && state.head.commit !== installed) return 'prepare';
  return 'check';
});

export const updateClickable = computed(() => updateAction.value !== 'preparing' || !releaseUpdates());

async function checkNow(): Promise<void> {
  if (releaseUpdates()) return checkRelease();
  await invoke('app_update_fetch').catch(() => undefined);
  await refresh();
}

export async function runUpdate(): Promise<void> {
  const action = updateAction.value;
  if (action === 'apply') return releaseUpdates() ? installRelease() : restart();
  if (action === 'check') return checkNow();
  if (action === 'prepare' || (action === 'preparing' && !releaseUpdates())) openUpdate('update');
}

export async function loadVersions(): Promise<void> {
  if (!isDesktop) return;
  if (releaseUpdates()) {
    appVersion.value ??= await invoke<string>('app_version').catch(() => null);
    if (releaseStatus.value.state === 'idle' && useSettings().values.value['app.autoUpdate']) await checkRelease();
    return;
  }
  await refresh();
}
