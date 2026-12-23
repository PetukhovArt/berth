import type { Entities } from '../../entities/session';
import { firstRunDismissed, firstRunOpen } from '../../shared/model/firstRun';

export { default as FirstRun } from './ui/FirstRun.vue';
export { default as LaunchScreen } from './ui/LaunchScreen.vue';
export { useLaunch } from './model/launch';

export function isFirstRun(entities: Entities | undefined): boolean {
  if (!entities || entities.workspaces.size === 0 || firstRunDismissed.value) return false;
  return firstRunOpen.value || entities.projects.size === 0;
}
