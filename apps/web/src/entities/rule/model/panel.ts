import { t } from '../../../shared/lib/i18n/i18n';
import { titleKey, useDock, type PanelSpec } from '../../../shared/model/dock';

const RULES_PANEL = 'rules';

const rulesPanel = (): PanelSpec => ({ id: RULES_PANEL, component: 'rules', title: t('rules.title'), params: titleKey('rules.title') });

export const reviveRules = (id: string): PanelSpec | undefined => (id === RULES_PANEL ? rulesPanel() : undefined);

export function openRules(): void {
  useDock().openPanel(rulesPanel());
}
