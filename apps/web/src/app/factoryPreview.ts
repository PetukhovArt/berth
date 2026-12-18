import { FactoryPreview } from '../widgets/factory-panel';
import { bindLocale } from '../shared/lib/i18n/i18n';

export function previewRoot() {
  bindLocale({ read: () => 'ru', write: () => undefined });
  return FactoryPreview;
}
