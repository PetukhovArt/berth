import { t } from '../../../shared/lib/i18n/i18n';
import { titleKey, useDock, type PanelSpec } from '../../../shared/model/dock';

const WORK_PANEL = 'work';

const workPanel = (): PanelSpec => ({ id: WORK_PANEL, component: 'work', title: t('work.title'), params: titleKey('work.title') });

export const reviveWork = (id: string): PanelSpec | undefined => (id === WORK_PANEL ? workPanel() : undefined);

export function openWork(): void {
  useDock().openPanel(workPanel());
}
