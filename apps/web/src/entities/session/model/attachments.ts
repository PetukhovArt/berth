import { acpAttachment, type AcpAttachment, type AcpAttachmentUpload } from './berth';

export const ATTACH_BUDGET = 3 * 1024 * 1024;
export const MAX_IMAGE_SOURCE_BYTES = 30 * 1024 * 1024;
export const MAX_TEXT_BYTES = 2 * 1024 * 1024;
const IMAGE_STEPS = [
  [2048, 0.85], [2048, 0.68], [1536, 0.78], [1536, 0.62], [1152, 0.72], [960, 0.6],
] as const;
const ATTACHMENT_OVERHEAD = 64;
const textEncoder = new TextEncoder();
let imageQueue: Promise<unknown> = Promise.resolve();

const sources = new Map<string, Promise<string>>();

export function attachmentSrc(attachment: Extract<AcpAttachment, { Image: unknown }>): Promise<string> {
  const { blob, mime } = attachment.Image;
  let hit = sources.get(blob);
  if (!hit) {
    hit = acpAttachment(blob).then((data) => `data:${mime};base64,${data}`);
    sources.set(blob, hit);
    hit.catch(() => sources.delete(blob));
  }
  return hit;
}

export const uploadSrc = (upload: AcpAttachmentUpload): string | null => ('Image' in upload ? `data:${upload.Image.mime};base64,${upload.Image.data}` : null);

export const uploadName = (upload: AcpAttachmentUpload): string => ('Image' in upload ? upload.Image.name : 'File' in upload ? upload.File.name : upload.WorktreeFile.path);

export const attachmentName = (attachment: AcpAttachment): string => ('Image' in attachment ? attachment.Image.name : 'File' in attachment ? attachment.File.name : attachment.WorktreeFile.path);

export async function attachmentUpload(attachment: AcpAttachment): Promise<AcpAttachmentUpload> {
  if ('Image' in attachment) {
    const { blob, mime, name } = attachment.Image;
    return { Image: { mime, name, data: await acpAttachment(blob) } };
  }
  if ('File' in attachment) {
    const { blob, mime, name } = attachment.File;
    const data = await acpAttachment(blob);
    const text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(Uint8Array.from(atob(data), (byte) => byte.charCodeAt(0)));
    return { File: { mime, name, text } };
  }
  return attachment;
}

function base64Of(file: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(',', 2)[1] ?? '');
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });
}

export type UploadFailure = 'notText' | 'overBudget' | 'unreadableImage';
export type PreparedUpload = { upload: AcpAttachmentUpload; optimized: boolean };

const bytes = (text: string) => textEncoder.encode(text).length;
export const uploadWeight = (upload: AcpAttachmentUpload): number => {
  if ('Image' in upload) return ATTACHMENT_OVERHEAD + bytes(upload.Image.name) + bytes(upload.Image.mime) + upload.Image.data.length;
  if ('File' in upload) return ATTACHMENT_OVERHEAD + bytes(upload.File.name) + bytes(upload.File.mime) + bytes(upload.File.text);
  return ATTACHMENT_OVERHEAD + bytes(upload.WorktreeFile.path);
};

export function isImageFile(file: File): boolean {
  return file.type.startsWith('image/') || ((!file.type || file.type === 'application/octet-stream') && /\.(?:jpe?g|png|gif|webp|heic|heif|avif|bmp)$/i.test(file.name));
}

export function clipboardFiles(data: DataTransfer): File[] {
  const items = Array.from(data.items ?? []).flatMap(item => {
    const file = item.kind === 'file' ? item.getAsFile() : null;
    return file ? [file] : [];
  });
  return data.files.length >= items.length ? Array.from(data.files) : items;
}

type DecodedImage = { source: CanvasImageSource; width: number; height: number; release: () => void };
async function decodeImage(file: File): Promise<DecodedImage | null> {
  const bitmap = typeof createImageBitmap === 'function' ? await createImageBitmap(file).catch(() => null) : null;
  if (bitmap) return { source: bitmap, width: bitmap.width, height: bitmap.height, release: () => bitmap.close() };
  const url = URL.createObjectURL(file);
  const image = new Image();
  try {
    image.src = url;
    await image.decode();
    return { source: image, width: image.naturalWidth, height: image.naturalHeight, release: () => { image.src = ''; URL.revokeObjectURL(url); } };
  } catch {
    URL.revokeObjectURL(url);
    return null;
  }
}

async function shrunk(file: File, room: number): Promise<PreparedUpload | UploadFailure> {
  const decoded = await decodeImage(file);
  if (!decoded) return 'unreadableImage';
  if (!decoded.width || !decoded.height) { decoded.release(); return 'unreadableImage'; }
  const canvas = document.createElement('canvas');
  const name = file.name.replace(/\.[^.]*$/, '') + '.jpg';
  const mime = 'image/jpeg';
  const metadata = ATTACHMENT_OVERHEAD + bytes(name) + bytes(mime);
  try {
    const context = canvas.getContext('2d');
    if (!context) return 'unreadableImage';
    let rendered = false;
    for (const [side, quality] of IMAGE_STEPS) {
      const scale = Math.min(1, side / Math.max(decoded.width, decoded.height));
      const width = Math.max(1, Math.round(decoded.width * scale));
      const height = Math.max(1, Math.round(decoded.height * scale));
      if (!rendered || width !== canvas.width || height !== canvas.height) {
        canvas.width = width;
        canvas.height = height;
        context.fillStyle = '#fff';
        context.fillRect(0, 0, width, height);
        context.drawImage(decoded.source, 0, 0, width, height);
        rendered = true;
      }
      const blob = await new Promise<Blob | null>(resolve => canvas.toBlob(resolve, mime, quality));
      if (!blob) return 'unreadableImage';
      if (metadata + 4 * Math.ceil(blob.size / 3) <= room) {
        const data = await base64Of(blob);
        const upload = { Image: { mime, name, data } };
        return uploadWeight(upload) <= room ? { upload, optimized: true } : 'overBudget';
      }
    }
    return 'overBudget';
  } finally {
    decoded.release();
    canvas.width = canvas.height = 1;
  }
}

export const originalImageWeight = (file: File): number => file.type.startsWith('image/') && !/^image\/hei[cf](?:-sequence)?$/i.test(file.type)
  ? ATTACHMENT_OVERHEAD + bytes(file.name) + bytes(file.type) + 4 * Math.ceil(file.size / 3)
  : Infinity;

export async function fileUpload(file: File, room: number): Promise<PreparedUpload | UploadFailure> {
  if (isImageFile(file)) {
    if (originalImageWeight(file) <= room) return { upload: { Image: { mime: file.type, name: file.name, data: await base64Of(file) } }, optimized: false };
    const work = imageQueue.then(() => shrunk(file, room));
    imageQueue = work.catch(() => undefined);
    return work;
  }
  let text: string;
  try {
    text = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true }).decode(await file.arrayBuffer());
  } catch {
    return 'notText';
  }
  if (text.includes('\u0000')) return 'notText';
  const upload = { File: { mime: file.type || 'text/plain', name: file.name, text } };
  return uploadWeight(upload) <= room ? { upload, optimized: false } : 'overBudget';
}
