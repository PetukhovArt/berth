import { computed, onScopeDispose, shallowRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { ATTACH_BUDGET, MAX_IMAGE_SOURCE_BYTES, MAX_TEXT_BYTES, fileUpload, isImageFile, originalImageWeight, uploadName, uploadWeight, type UploadFailure } from './attachments';
import type { AcpAttachmentUpload } from './berth';

type Selected = { id: number; file: File };
type Preparing = Selected & { state: 'preparing' };
type Failed =
  | (Selected & { state: 'failed'; reason: 'overBudget' | 'unreadableImage' })
  | { id: number; name: string; state: 'failed'; reason: 'notText' | 'noImages' }
  | { id: number; name: string; state: 'failed'; reason: 'tooLarge'; limit: number }
  | { id: number; state: 'failed'; reason: 'selectionLimit' };
type ReadyBase = { id: number; state: 'ready'; upload: AcpAttachmentUpload; optimized: boolean };
type ReadySelected = ReadyBase & Selected;
type Ready = ReadySelected | (ReadyBase & { upload: Extract<AcpAttachmentUpload, { WorktreeFile: unknown }> });
type AttachmentEntry = Preparing | Failed | Ready;
type FileEntry = Preparing | ReadySelected;

const MB = 1024 * 1024;
const MAX_ENTRIES = 32;
const MAX_IMAGE_SOURCE_TOTAL_BYTES = 5 * MAX_IMAGE_SOURCE_BYTES;
const sourceLimit = (file: File) => isImageFile(file) ? MAX_IMAGE_SOURCE_BYTES : MAX_TEXT_BYTES;
const imageSourceBytes = (entry: AttachmentEntry) => 'file' in entry && isImageFile(entry.file) ? entry.file.size : 0;
const selectionMarker = (entry: AttachmentEntry) => entry.state === 'failed' && entry.reason === 'selectionLimit';
const fileEntry = (entry: AttachmentEntry): entry is FileEntry => entry.state === 'preparing' || (entry.state === 'ready' && 'file' in entry);
const weight = (entry: Ready) => uploadWeight(entry.upload);

export function createAttachmentDraft() {
  const entries = shallowRef<readonly AttachmentEntry[]>([]);
  const pending = computed(() => entries.value.filter((entry): entry is Ready => entry.state === 'ready'));
  const working = shallowRef(false);
  const preparing = computed(() => working.value || entries.value.some(entry => entry.state === 'preparing'));
  const failed = computed(() => entries.value.some(entry => entry.state === 'failed'));
  let held: readonly Ready[] | undefined;
  let nextId = 0;
  let revision = 0;
  let draining: Promise<void> | undefined;
  const selection = () => [...entries.value, ...(held ?? [])].filter(entry => !selectionMarker(entry));
  const room = () => ATTACH_BUDGET - pending.value.reduce((sum, entry) => sum + weight(entry), 0);
  const update = (original: AttachmentEntry, replacement: AttachmentEntry) => {
    entries.value = entries.value.map(entry => entry === original ? replacement : entry);
  };

  function rejectSelection() {
    if (!entries.value.some(selectionMarker)) entries.value = [{ id: nextId++, state: 'failed', reason: 'selectionLimit' }, ...entries.value];
  }

  function fail(entry: Preparing, reason: UploadFailure | 'noImages') {
    if (reason === 'overBudget' || reason === 'unreadableImage') update(entry, { ...entry, state: 'failed', reason });
    else update(entry, { id: entry.id, name: entry.file.name, state: 'failed', reason });
  }

  async function prepare(entry: FileEntry, budget: number, version: number): Promise<number> {
    if (entry.state === 'ready' && weight(entry) <= budget) return weight(entry);
    const queued: Preparing = { id: entry.id, file: entry.file, state: 'preparing' };
    update(entry, queued);
    if (budget <= 0) { fail(queued, 'overBudget'); return 0; }
    const result = await fileUpload(queued.file, budget).catch((): UploadFailure => isImageFile(queued.file) ? 'unreadableImage' : 'notText');
    if (!entries.value.includes(queued)) return 0;
    if (typeof result === 'string') {
      if (revision === version) fail(queued, result);
      return 0;
    }
    const size = uploadWeight(result.upload);
    if (size > budget) {
      if (revision === version) fail(queued, 'overBudget');
      return 0;
    }
    update(queued, { id: queued.id, file: queued.file, state: 'ready', ...result });
    return size;
  }

  async function drain(images: () => boolean) {
    for (;;) {
      const version = revision;
      for (const entry of entries.value) {
        if (entry.state === 'preparing' && isImageFile(entry.file) && !images()) fail(entry, 'noImages');
      }
      let remaining = ATTACH_BUDGET - pending.value.reduce((sum, entry) => sum + ('WorktreeFile' in entry.upload ? weight(entry) : 0), 0);
      const files = entries.value.filter(fileEntry).filter(entry => !isImageFile(entry.file));
      for (const entry of files) {
        remaining -= await prepare(entry, remaining, version);
        if (revision !== version) break;
      }
      if (revision !== version) continue;
      const photos = entries.value.filter(fileEntry).filter(entry => isImageFile(entry.file));
      const readyWeight = photos.reduce((sum, entry) => sum + (entry.state === 'ready' ? weight(entry) : 0), 0);
      const fresh = photos.filter(entry => entry.state === 'preparing');
      const originalWeight = fresh.reduce((sum, entry) => sum + originalImageWeight(entry.file), 0);
      if (readyWeight + originalWeight <= remaining) {
        remaining -= readyWeight;
        for (const entry of fresh) {
          remaining -= await prepare(entry, remaining, version);
          if (revision !== version) break;
        }
      } else {
        for (const [index, entry] of photos.entries()) {
          remaining -= await prepare(entry, Math.floor(remaining / (photos.length - index)), version);
          if (revision !== version) break;
        }
      }
      if (revision === version) return;
    }
  }

  function run(images: () => boolean) {
    if (!draining) {
      working.value = true;
      draining = Promise.resolve().then(() => drain(images)).finally(() => {
        draining = undefined;
        working.value = false;
        if (entries.value.some(entry => entry.state === 'preparing')) void run(images);
      });
    }
    return draining;
  }

  function add(files: readonly File[], images: () => boolean) {
    if (!files.length) return;
    const selected = selection();
    const sourceBytes = files.reduce((sum, file) => sum + (isImageFile(file) && file.size <= sourceLimit(file) ? file.size : 0), 0);
    if (selected.length + files.length > MAX_ENTRIES || selected.reduce((sum, entry) => sum + imageSourceBytes(entry), sourceBytes) > MAX_IMAGE_SOURCE_TOTAL_BYTES) {
      rejectSelection();
      return;
    }
    entries.value = [...entries.value, ...files.map((file): AttachmentEntry => file.size > sourceLimit(file)
      ? { id: nextId++, state: 'failed', reason: 'tooLarge', name: file.name, limit: sourceLimit(file) / MB }
      : { id: nextId++, state: 'preparing', file })];
    revision++;
    return run(images);
  }

  function retry(id: number, images: () => boolean) {
    const entry = entries.value.find(item => item.id === id);
    if (entry?.state !== 'failed' || !('file' in entry)) return;
    update(entry, { id, file: entry.file, state: 'preparing' });
    revision++;
    return run(images);
  }

  function addPath(path: string) {
    if (selection().length >= MAX_ENTRIES) { rejectSelection(); return true; }
    const upload = { WorktreeFile: { path } };
    const heldPaths = held?.reduce((sum, entry) => sum + ('WorktreeFile' in entry.upload ? weight(entry) : 0), 0) ?? 0;
    if (uploadWeight(upload) > room() - heldPaths) return false;
    entries.value = [...entries.value, { id: nextId++, state: 'ready', upload, optimized: false }];
    revision++;
    return true;
  }

  function beginSend() {
    if (held || preparing.value || failed.value) return null;
    held = pending.value;
    entries.value = [];
    return held;
  }

  function finishSend(accepted: boolean, images: () => boolean) {
    const submitted = held;
    held = undefined;
    if (!accepted && submitted?.length) {
      entries.value = [...submitted, ...entries.value];
      revision++;
      void run(images);
    }
  }

  function remove(id: number) {
    entries.value = entries.value.filter(entry => entry.id !== id);
    revision++;
  }

  function clear() {
    held = undefined;
    entries.value = [];
    revision++;
  }

  return { entries, pending, preparing, failed, add, retry, addPath, beginSend, finishSend, remove, clear };
}

export function useAttachments(images: () => boolean, notify: (text: string) => void, draft?: ReturnType<typeof createAttachmentDraft>) {
  const owner = draft ?? createAttachmentDraft();
  if (!draft) onScopeDispose(owner.clear);
  const label = (entry: AttachmentEntry) => entry.state === 'ready' ? uploadName(entry.upload) : 'file' in entry ? entry.file.name : 'name' in entry ? entry.name : t('chat.attach.selectionTitle');
  const error = (entry: Failed) => entry.reason === 'selectionLimit'
    ? t('chat.attach.selectionLimit', { count: MAX_ENTRIES, limit: MAX_IMAGE_SOURCE_TOTAL_BYTES / MB })
    : t(`chat.attach.${entry.reason}`, { name: label(entry), limit: 'limit' in entry ? entry.limit : 0 });
  return {
    entries: owner.entries,
    pending: owner.pending,
    uploads: computed(() => owner.pending.value.map(entry => entry.upload)),
    preparing: owner.preparing,
    failed: owner.failed,
    add: (files: readonly File[]) => owner.add(files, images),
    retry: (id: number) => owner.retry(id, images),
    addPath: (path: string) => { if (!owner.addPath(path)) notify(t('chat.attach.overBudget', { name: path })); },
    beginSend: owner.beginSend,
    finishSend: (accepted: boolean) => owner.finishSend(accepted, images),
    remove: owner.remove,
    label,
    error,
  };
}
