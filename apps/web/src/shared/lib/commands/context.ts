import { shallowRef } from 'vue';
import { view } from '../../model/nav';
import { useIsPhone } from '../../ui/kit';
import { hostPlatform, isMac } from '../platform';
import type { Context } from './when';

export type KeyContext = {
  terminalFocus: boolean;
  chatFocus: boolean;
  editorFocus: boolean;
  inputFocus: boolean;
  paletteOpen: boolean;
  view: string;
  isMac: boolean;
  selfUpdate: boolean;
  releaseUpdate: boolean;
  nativeMenu: boolean;
  phone: boolean;
};

export const paletteOpen = shallowRef(false);
export const palettePreviousFocus = shallowRef<HTMLElement | null>(null);

const phone = useIsPhone();
const INPUT_TAGS = new Set(['INPUT', 'TEXTAREA', 'SELECT']);

export function readContext(target: EventTarget | null): KeyContext & Context {
  const element = target instanceof Element ? target : document.activeElement;
  const terminalFocus = Boolean(element?.closest('.xterm'));
  const inputFocus = !terminalFocus && element instanceof HTMLElement && (INPUT_TAGS.has(element.tagName) || element.isContentEditable);
  const editorFocus = Boolean(element?.closest('.cm-editor'));
  const chatFocus = Boolean(element?.closest('.chat-view'));
  return { terminalFocus, chatFocus, editorFocus, inputFocus, paletteOpen: paletteOpen.value, view: view.value.kind, isMac, selfUpdate: hostPlatform.value.selfUpdate, releaseUpdate: hostPlatform.value.releaseUpdate, nativeMenu: hostPlatform.value.windowChrome.nativeMenu, phone: phone.value };
}
