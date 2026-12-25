import { effectScope, shallowRef, watch, type Ref } from 'vue';
import { isDesktop } from '../../../bridge';
import { createAttachmentDraft, type AcpAttachment } from '../../../entities/session';
import { useDock } from '../../../shared/model/dock';

export function createComposerDraft(text: Ref<string> = shallowRef('')) {
  const attachments = createAttachmentDraft();
  return {
    text,
    attachments,
    restoredAttachments: shallowRef<readonly AcpAttachment[]>([]),
    sending: shallowRef(false),
    pending: shallowRef<{
      text: string;
      attachments: Readonly<typeof attachments.pending.value>;
      restoredAttachments: readonly AcpAttachment[];
    } | null>(null),
  };
}

export type ComposerDraft = ReturnType<typeof createComposerDraft>;

const drafts = new Map<string, { draft: ComposerDraft; dispose: () => void }>();
const storageKey = (panelId: string) => `berth.chat.draft.${panelId}`;

function readText(panelId: string): string {
  if (isDesktop) return '';
  try {
    return sessionStorage.getItem(storageKey(panelId)) ?? '';
  } catch {
    return '';
  }
}

function writeText(panelId: string, text: string): void {
  if (isDesktop) return;
  try {
    if (text) sessionStorage.setItem(storageKey(panelId), text);
    else sessionStorage.removeItem(storageKey(panelId));
  } catch {
    return;
  }
}

let watching = false;

export function composerDraftFor(panelId?: string): ComposerDraft {
  if (!panelId) return createComposerDraft();
  const saved = drafts.get(panelId);
  if (saved) return saved.draft;
  if (!watching) {
    watching = true;
    const { openPanelIds } = useDock();
    effectScope(true).run(() => watch(openPanelIds, (open, previous) => {
      for (const id of previous) {
        if (open.has(id)) continue;
        drafts.get(id)?.dispose();
        drafts.delete(id);
        writeText(id, '');
      }
    }));
  }
  const draft = createComposerDraft(shallowRef(readText(panelId)));
  const scope = effectScope(true);
  scope.run(() => watch([draft.text, draft.pending], ([text, pending]) => {
    writeText(panelId, text || pending?.text || '');
  }, { flush: 'sync' }));
  drafts.set(panelId, { draft, dispose: () => { draft.attachments.clear(); scope.stop(); } });
  return draft;
}
