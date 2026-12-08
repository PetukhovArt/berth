import { t } from '../../../shared/lib/i18n/i18n';
import { titleKey, useDock, type PanelSpec } from '../../../shared/model/dock';

const FACTORY_PANEL = 'factory';

const factoryPanel = (): PanelSpec => ({ id: FACTORY_PANEL, component: 'factory', title: t('factory.title'), params: titleKey('factory.title') });

export const reviveFactory = (id: string): PanelSpec | undefined => (id === FACTORY_PANEL ? factoryPanel() : undefined);

export function openFactory(): void {
  useDock().openPanel(factoryPanel());
}
