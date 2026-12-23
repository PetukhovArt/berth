import { computed, shallowRef } from 'vue';
import { isDesktop } from '../../../bridge';
import { hostText } from '../../../shared/lib/i18n/hostText';
import type { useBerth } from '../../../entities/session';

type Berth = NonNullable<ReturnType<typeof useBerth>>;

const GRACE_MS = 8000;

export type Launch =
  | { kind: 'ready' }
  | { kind: 'starting' }
  | { kind: 'offline' | 'remote_unavailable'; detail: string | null }
  | { kind: 'incompatible'; detail: string | null; canRestartDaemon: boolean; canUpdateApp: boolean };

const settled = shallowRef(false);
let timer: ReturnType<typeof setTimeout> | undefined;

function startGrace() {
  timer ??= setTimeout(() => (settled.value = true), GRACE_MS);
}

export function useLaunch(berth: Berth | null) {
  startGrace();
  return computed<Launch>(() => {
    if (!berth || berth.hasConnected.value) return { kind: 'ready' };
    const connection = berth.connection.value;
    if (connection.state === 'connected') return { kind: 'ready' };
    if (!settled.value) return { kind: 'starting' };
    const detail = hostText(connection.message) ?? null;
    switch (connection.state) {
      case 'connecting':
        return isDesktop ? { kind: 'starting' } : { kind: 'remote_unavailable', detail };
      case 'incompatible':
        return { kind: 'incompatible', detail, canRestartDaemon: connection.canRestartDaemon, canUpdateApp: connection.canUpdateApp };
      default:
        return { kind: connection.state, detail };
    }
  });
}
