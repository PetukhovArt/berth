import { watchEffect } from 'vue';
import { initKeymap } from '../shared/lib/commands/dispatcher';
import { t } from '../shared/lib/i18n/i18n';
import { setTranslator } from '../shared/lib/i18n/translate';
import { loadHostPlatform } from '../shared/lib/platform';
import { initAppearance } from '../shared/ui/appearance';
import { setMotionEnabled } from '../shared/ui/motion/motion';
import { initStatusAnimation } from '../shared/ui/motion/statusAnimation';
import { useSettings } from '../shared/config/settings/store';
import { initAttention, onAttention } from '../features/attention';
import { pushNotice, pushToPhones } from '../features/web-push';
import { loadWatchedMergeRequests } from '../features/watch-merge-request';
import { initOverlaps } from '../features/overlaps';
import { initCleanup } from '../features/cleanup';
import { initAutoUpdate, initUpdate } from '../features/update';
import { initWorkTree } from '../features/work-tree';
import { initPromptQueue } from '../entities/session';
import { initSubscriptionLimits } from '../entities/subscription-limits';
import { initBerthIdleSync } from './berthIdle';
import { initLocale } from './locale';
import { initTray } from './tray';

function blockFileNavigation(): () => void {
  const block = (event: DragEvent) => {
    if (event.dataTransfer?.types.includes('Files')) event.preventDefault();
  };
  window.addEventListener('dragover', block);
  window.addEventListener('drop', block);
  return () => {
    window.removeEventListener('dragover', block);
    window.removeEventListener('drop', block);
  };
}

export function initApp(): () => void {
  const disposers: (() => void)[] = [];
  disposers.push(initLocale());
  disposers.push(blockFileNavigation());
  setTranslator(t);
  void loadHostPlatform();
  disposers.push(initAppearance());
  disposers.push(initBerthIdleSync());
  const { values } = useSettings();
  disposers.push(watchEffect(() => setMotionEnabled(values.value['ui.animations'])));
  disposers.push(initStatusAnimation(() => (values.value['ui.animations'] ? values.value['ui.statusAnimation'] : 'off')));
  disposers.push(initKeymap());
  disposers.push(initTray());
  disposers.push(initAttention());
  disposers.push(onAttention((event) => (event.agent ? pushToPhones({ key: event.key, id: event.agent }, event.kind, event.text) : pushNotice(event.key, event.text, event.url))));
  void loadWatchedMergeRequests();
  disposers.push(initOverlaps());
  disposers.push(initCleanup());
  disposers.push(initUpdate());
  disposers.push(initAutoUpdate());
  disposers.push(initWorkTree());
  disposers.push(initPromptQueue());
  disposers.push(initSubscriptionLimits());
  return () => {
    for (const dispose of disposers.splice(0).reverse()) dispose();
  };
}
