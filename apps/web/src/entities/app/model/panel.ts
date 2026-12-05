import { shallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { titleKey, useDock, type PanelSpec } from '../../../shared/model/dock';

export const pickedApp = shallowRef<{ name: string } | null>(null);

const APPS_PANEL = 'apps';
const APP_PREFIX = 'app:';

const appsPanel = (): PanelSpec => ({ id: APPS_PANEL, component: 'apps', title: t('apps.title'), params: titleKey('apps.title') });

const appPanel = (name: string): PanelSpec => ({ id: `${APP_PREFIX}${name}`, component: 'app', title: name, params: { name }, renderer: 'always' });

export const isAppPanel = (id: string): boolean => id === APPS_PANEL || id.startsWith(APP_PREFIX);

export function reviveApp(id: string): PanelSpec | undefined {
  if (id === APPS_PANEL) return appsPanel();
  return id.startsWith(APP_PREFIX) && id.length > APP_PREFIX.length ? appPanel(id.slice(APP_PREFIX.length)) : undefined;
}

export function openApps(): void {
  useDock().openPanel(appsPanel());
}

export function openApp(name: string): void {
  useDock().openPanel(appPanel(name));
  pickedApp.value = { name };
}
