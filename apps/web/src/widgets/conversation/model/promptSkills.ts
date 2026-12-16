import type { SlashCommand } from '../../../entities/session';

type Span = { start: number; end: number; name: string };
export type PromptPart = { text: string; skill?: string };

const lexical = /(\x60+)|(?:^|(?<=\s))\/([a-z][a-z0-9_:.+-]*)(?=\s|$)/gi;
const partial = /(?:^|(?<=\s))\/([a-z][a-z0-9_:.+-]*|)$/i;
const omittedLine = /^(?: {4}| {0,3}[\t>])/;
const fenceLine = /^ {0,3}(\x60{3,}|~{3,})(.*)$/;

function scan(text: string, fn: (span: Span) => void): boolean {
  let inline = 0;
  let fence: string | null = null;
  let excluded = false;
  let offset = 0;
  for (const line of text.split('\n')) {
    const startOfLine = offset;
    offset += line.length + 1;
    const delimiter = fenceLine.exec(line);
    if (delimiter?.[1]) {
      const marker = delimiter[1];
      const tail = delimiter[2] ?? '';
      if (fence && fence[0] === marker[0] && marker.length >= fence.length && !tail.trim()) {
        fence = null;
        excluded = true;
        continue;
      }
      if (!fence && (marker[0] !== '\x60' || !tail.includes('\x60'))) {
        fence = marker;
        inline = 0;
      }
    }
    excluded = !!fence || omittedLine.test(line);
    if (excluded) continue;
    for (const match of line.matchAll(lexical)) {
      if (match[1]) {
        const previous = line.slice(0, match.index).match(/\\+$/)?.[0].length ?? 0;
        if (inline === match[1].length) inline = 0;
        else if (!inline && previous % 2 === 0) inline = match[1].length;
      } else if (!inline && match[2]) {
        const start = startOfLine + match.index;
        fn({ start, end: start + match[0].length, name: match[2] });
      }
    }
  }
  return excluded || inline !== 0;
}

export function promptSkillParts(text: string, known: ReadonlyMap<string, SlashCommand>): PromptPart[] {
  if (!known.size) return [];
  const parts: PromptPart[] = [];
  let previous = 0;
  scan(text, ({ start, end, name }) => {
    const skill = known.get(name.toLowerCase());
    if (!skill) return;
    if (start > previous) parts.push({ text: text.slice(previous, start) });
    parts.push({ text: text.slice(start, end), skill: skill.name });
    previous = end;
  });
  if (!parts.length) return [];
  if (previous < text.length) parts.push({ text: text.slice(previous) });
  return parts;
}

export function promptSkillAtCursor(text: string, cursor: number): Span | null {
  const before = text.slice(0, cursor);
  const match = partial.exec(before);
  if (!match || scan(before.slice(0, match.index), () => undefined)) return null;
  const suffix = /^[a-z0-9_:.+-]*/i.exec(text.slice(cursor))?.[0] ?? '';
  const end = cursor + suffix.length;
  if (text[end] && !/\s/.test(text[end])) return null;
  return { start: match.index, end, name: match[1] ?? '' };
}
