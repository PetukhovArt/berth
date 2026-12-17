import { computed, onScopeDispose, shallowRef, watch } from 'vue';
import { useDock } from '../../../shared/model/dock';

export type InboxDraft = { text: string; start: number; end: number; direction: 'forward' | 'backward' | 'none' };
export type InboxChat = { key?: string; offset: number; top: number; draft?: InboxDraft };
const chats = new Map<string, () => InboxChat>();
const sidebars = new Set<() => () => void>();
const detour = shallowRef<{ from: string; to: string; title: string; chat?: InboxChat; restore: (() => void)[] } | null>(null);
export const inboxChatReturn = shallowRef<{ panel: string; state: InboxChat } | null>(null);

export function useInboxSidebarContext(capture: () => () => void) {
  sidebars.add(capture);
  onScopeDispose(() => sidebars.delete(capture));
}

export function useInboxChatContext(panel: string | undefined, capture: () => InboxChat) {
  if (!panel) return;
  chats.set(panel, capture);
  onScopeDispose(() => { if (chats.get(panel) === capture) chats.delete(panel); });
}

export function openFromInbox(open: () => void) {
  const dock = useDock();
  const from = dock.activeKey.value;
  const previous = detour.value;
  const origin = previous && previous.to === from ? previous : from ? {
    from, title: dock.activeTitle.value, chat: chats.get(from)?.(), restore: [...sidebars].map((capture) => capture()),
  } : null;
  open();
  const to = dock.activeKey.value;
  if (origin && to && to !== origin.from) detour.value = { ...origin, to };
}

export function useInboxReturn() {
  const dock = useDock();
  watch([dock.activeKey, dock.shown], ([key]) => {
    if (detour.value && (key !== detour.value.to || !dock.api.value?.getPanel(detour.value.from))) detour.value = null;
    if (inboxChatReturn.value && key !== inboxChatReturn.value.panel) inboxChatReturn.value = null;
  });
  const title = computed(() => detour.value && dock.api.value?.getPanel(detour.value.from) ? detour.value.title : null);
  function back() {
    const saved = detour.value;
    detour.value = null;
    if (!saved) return;
    const panel = dock.api.value?.getPanel(saved.from);
    if (!panel) return;
    if (saved.chat) inboxChatReturn.value = { panel: saved.from, state: saved.chat };
    panel.api.setActive();
    for (const restore of saved.restore) restore();
  }
  return { title, back };
}
