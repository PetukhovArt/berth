import type { TranscriptMessage } from '../../../entities/session';

const INDEX = /^\[(?:verbatim|claude)-compact: L3 index \| \d+ calls folded; their full text and outputs \(\d+ chars\) saved to .+[/\\]compact-offload[/\\][^/\\]+[/\\]turn-[^/\\]+\.txt; @L(?:<n>)? is the line there, Read it with offset n\]$/;
const STAGE = /^\[(?:verbatim|claude)-compact: L3 stage fold \| (?:the stage's calls and narration are cut;|tool outputs and long narration are cut, one line per call;) full stage \(\d+ chars\) saved to .+[/\\]compact-offload[/\\][^/\\]+[/\\]stage-[^/\\]+\.txt; Read it if needed\]$/;
const INDEX_LINE = /^(?:Changed \(Read for the current content\)|Ran|Fetched \(rerun for the current state\)|Read|User answered|User \(queued\)|User|Hand-back): /;

export function visibleMessage(message: TranscriptMessage): TranscriptMessage | null {
  const { text } = message;
  if (message.tool || message.shell || message.attachments?.length || !text.includes('-compact: L3 ')) return message;
  const lines = text.split(/\r?\n/);
  let fence: string | undefined;
  let start = 0;
  const kept: string[] = [];
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index]!;
    const marker = /^ {0,3}(`{3,}|~{3,})/.exec(line)?.[1];
    if (fence) {
      if (marker?.startsWith(fence) && line.trim() === marker) fence = undefined;
      continue;
    }
    if (marker) fence = marker;
    if (STAGE.test(line) && index === 0 && message.role === 'assistant') return null;
    if (!INDEX.test(line)) continue;
    let end = index + 1;
    while (end < lines.length && INDEX_LINE.test(lines[end]!)) end++;
    if (lines[end] === 'Noted on the way:' || lines[end] === 'Replied:') end = lines.length;
    if (index === 0 && end === lines.length) return null;
    if (message.role === 'user') return message;
    kept.push(...lines.slice(start, index));
    start = end;
    index = end - 1;
  }
  if (!start) return message;
  const visible = kept.concat(lines.slice(start)).join(text.includes('\r\n') ? '\r\n' : '\n').replace(/^(?:\r?\n)+/, '').trimEnd();
  return visible ? { ...message, text: visible } : null;
}
