import type { AcpAttachment, AcpItem, AcpItemAt, AcpPlanEntry } from './berth';
import type { TranscriptMessage } from './external';
import type { PlanItem } from './plan';
import { t } from '../../../shared/lib/i18n/i18n';

const OUTPUT_CHARS = 4000;

const PLAN_STATES: Record<string, PlanItem['state']> = { completed: 'done', in_progress: 'doing', pending: 'todo' };
const EXIT_BY_STATUS: Readonly<Record<string, number>> = { completed: 0, failed: 1 };
const TOOL_STATUSES =['pending', 'in_progress', 'failed'] as const;

const isKnownStatus = (status: string): status is (typeof TOOL_STATUSES)[number] => (TOOL_STATUSES as readonly string[]).includes(status);
const toolStatus = (status: string) => (isKnownStatus(status) ? t(`agents.sessionView.toolStatus.${status}`) : status);

const fenced = (text: string, lang: string, preview = false) => {
  const clipped = preview && text.length > OUTPUT_CHARS ? `${text.slice(0, OUTPUT_CHARS)}\n…` : text;
  const fence = clipped.includes('```') ? '````' : '```';
  return `${fence}${lang}\n${clipped}\n${fence}`;
};

const quoted = (text: string) =>
  text
    .split('\n')
    .map((line) => `> ${line}`)
    .join('\n');

function diffText(diff: { path: string; old: string | null; new: string }): string {
  const removed = (diff.old ?? '').split('\n').filter((line, index, lines) => line || index < lines.length - 1);
  const added = diff.new.split('\n');
  return [`--- ${diff.path}`, `+++ ${diff.path}`, ...removed.map((line) => `-${line}`), ...added.map((line) => `+${line}`)].join('\n');
}

const splitLines = (text: string) => (text ? text.replace(/\n$/, '').split('\n') : []);

function lineDelta(before: string, after: string): { additions: number; deletions: number } {
  const old = splitLines(before);
  const next = splitLines(after);
  let head = 0;
  while (head < old.length && head < next.length && old[head] === next[head]) head++;
  let tail = 0;
  while (tail < old.length - head && tail < next.length - head && old[old.length - 1 - tail] === next[next.length - 1 - tail]) tail++;
  return { additions: next.length - head - tail, deletions: old.length - head - tail };
}

function toMessages(seq: number, item: AcpItem, detailId?: string | null): TranscriptMessage[] {
  const key = `acp:${seq}`;
  const base = { key, at: null, tool: null, ...(detailId ? { acpDetail: { seq, id: detailId } } : {}) };
  if ('User' in item) return [{ ...base, role: 'user', text: item.User.text, ...(item.User.attachments?.length ? { attachments: item.User.attachments } : {}) }];
  if ('Assistant' in item) return item.Assistant.text ? [{ ...base, role: 'assistant', text: item.Assistant.text, acpAnswerFragment: true }] : [];
  if ('Thought' in item) return item.Thought.text.trim() ? [{ ...base, role: 'assistant', text: quoted(item.Thought.text), thought: true }] : [];
  if ('Notice' in item) {
    const { text, diagnostic } = item.Notice;
    return [{ ...base, role: 'assistant', text: diagnostic ? text : `_${text}_`, ...(diagnostic ? { diagnostic } : {}) }];
  }
  if ('Plan' in item) return detailId ? [{ ...base, role: 'assistant', text: t('chat.history.plan') }] : [];
  const tool = item.Tool;
  const label = [tool.detail, tool.status === 'completed' ? '' : toolStatus(tool.status)].filter(Boolean).join(' · ');
  const edits = tool.diff ? [{ path: tool.diff.path, ...lineDelta(tool.diff.old ?? '', tool.diff.new) }] : [];
  const exit = tool.kind === 'execute' ? EXIT_BY_STATUS[tool.status] : undefined;
  const out: TranscriptMessage[] = [{ ...base, role: 'assistant', tool: tool.title || tool.kind, text: label, toolKind: tool.kind, toolStatus: tool.status, toolSubject: tool.detail ?? '', edits, ...(tool.status === 'failed' ? { failed: true } : {}), ...(exit === undefined ? {} : { exit }) }];
  if (tool.diff) out.push({ ...base, key: `${key}:diff`, role: 'assistant', text: tool.diff.path, acpDetail: undefined, shell: 'output', markdown: fenced(diffText(tool.diff), 'diff', !!detailId), callOf: key });
  if (tool.output) out.push({ ...base, key: `${key}:output`, role: 'assistant', text: tool.output, acpDetail: undefined, shell: 'output', markdown: fenced(tool.output, '', !!detailId), callOf: key });
  return out;
}

const converted = new WeakMap<AcpItem, TranscriptMessage[]>();

function messagesOf(at: AcpItemAt): TranscriptMessage[] {
  let hit = converted.get(at.item);
  if (!hit) {
    hit = toMessages(at.seq, at.item, at.detail_id);
    converted.set(at.item, hit);
  }
  return hit;
}

export type RewindOption = { seq: number; files: boolean };

export function acpRewinds(items: readonly AcpItemAt[], atStart = true): Map<string, RewindOption> {
  const out = new Map<string, RewindOption>();
  let previousAfter = atStart;
  for (const { seq, item } of items) {
    if (!('User' in item)) continue;
    const rewind = item.User.rewind;
    if (rewind && previousAfter) out.set(`acp:${seq}`, { seq, files: rewind.checkpoint !== null });
    previousAfter = !!rewind?.after;
  }
  return out;
}

export const acpMessages = (items: readonly AcpItemAt[]): TranscriptMessage[] => items.flatMap(messagesOf);

export type AcpDetailContent = { text: string; attachments?: readonly AcpAttachment[] };

export function acpFullDetail(item: AcpItem): AcpDetailContent {
  if ('Tool' in item) return { text: [item.Tool.detail, item.Tool.diff && diffText(item.Tool.diff), item.Tool.output].filter(Boolean).join('\n\n') };
  if ('User' in item) return { text: item.User.text, attachments: item.User.attachments };
  if ('Assistant' in item) return { text: item.Assistant.text };
  if ('Thought' in item) return { text: item.Thought.text };
  if ('Notice' in item) return { text: item.Notice.text };
  return { text: item.Plan.entries.map((entry) => t('chat.history.planEntry', { status: entry.status, text: entry.content })).join('\n') };
}

export const isTerminalReturn = (item: AcpItem) => 'Notice' in item && item.Notice.text ===
  'Back in the chat. The turns taken in the terminal are not shown here, but the agent still has them.';

export function withTerminalHistory(items: readonly AcpItemAt[], history: readonly TranscriptMessage[]): TranscriptMessage[] {
  if (!history.length) return acpMessages(items);

  const prompts = history.flatMap((message, index) => message.role === 'user' ? [{ index, text: message.text.trim() }] : []);
  const nextPrompt = new Map(prompts.map((prompt, index) => [prompt.index, prompts[index + 1]?.index ?? history.length]));
  const anchors = new Map<number, number>();
  let before = prompts.length;
  let answer = '';
  for (let index = items.length - 1; index >= 0; index--) {
    const { seq, item } = items[index]!;
    if ('Assistant' in item && item.Assistant.text.trim()) answer = item.Assistant.text.trim().slice(0, 80);
    if (isTerminalReturn(item)) answer = '';
    if (!('User' in item)) continue;
    const text = item.User.text.trim();
    const matches = (prompt: (typeof prompts)[number], position: number) => position < before && prompt.text === text;
    const matchingAnswer = answer ? prompts.findLastIndex((prompt, position) => matches(prompt, position) &&
      history.slice(prompt.index + 1, nextPrompt.get(prompt.index)).some((message) => !message.tool && message.text.includes(answer))) : -1;
    const match = matchingAnswer >= 0 ? matchingAnswer : prompts.findLastIndex(matches);
    answer = '';
    if (match < 0) continue;
    anchors.set(seq, prompts[match]!.index);
    before = match;
  }

  const remaining = [...anchors.values()];
  const messages: TranscriptMessage[] = [];
  let from = 0;
  for (const row of items) {
    const anchor = anchors.get(row.seq);
    if (anchor !== undefined) {
      remaining.pop();
      from = nextPrompt.get(anchor) ?? history.length;
    }
    if (isTerminalReturn(row.item)) {
      const until = remaining.at(-1) ?? history.length;
      messages.push(...history.slice(from, until));
      from = until;
    } else {
      messages.push(...messagesOf(row));
    }
  }
  return messages;
}

const toPlan = (entries: AcpPlanEntry[]): PlanItem[] => entries.map((entry) => ({ text: entry.content, state: PLAN_STATES[entry.status] ?? 'todo' }));

export function acpPlan(items: readonly AcpItemAt[]): PlanItem[] {
  const last = items.findLast((at) => 'Plan' in at.item)?.item;
  return last && 'Plan' in last ? toPlan(last.Plan.entries) : [];
}
