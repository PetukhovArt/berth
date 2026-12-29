import { isPrompt, type FileEdit, type TranscriptMessage } from '../../../entities/session';
import { visibleMessage } from './visibleMessage';

export type ToolCategory = 'read' | 'edit' | 'run' | 'search' | 'fetch' | 'other';
export type ToolCall = { message: TranscriptMessage; category: ToolCategory; details: TranscriptMessage[] };
export type ChangedFile = FileEdit;
export type ChatBlock =
  | { type: 'prompt'; key: string; message: TranscriptMessage }
  | { type: 'turn'; key: string; seconds: number | null; model: string | null }
  | { type: 'tools'; key: string; calls: ToolCall[]; seconds: number | null }
  | { type: 'subagents'; key: string; callIds: string[] }
  | { type: 'child-activities'; key: string; callIds: string[] }
  | { type: 'message'; key: string; message: TranscriptMessage; sourceKeys?: string[] }
  | { type: 'files'; key: string; files: ChangedFile[] };

const CATEGORY_BY_TOOL: Readonly<Record<string, ToolCategory>> = {
  Read: 'read',
  NotebookRead: 'read',
  read_file: 'read',
  view_image: 'read',
  Edit: 'edit',
  MultiEdit: 'edit',
  Write: 'edit',
  NotebookEdit: 'edit',
  apply_patch: 'edit',
  write: 'edit',
  search_replace: 'edit',
  Bash: 'run',
  BashOutput: 'run',
  KillShell: 'run',
  shell: 'run',
  exec_command: 'run',
  write_stdin: 'run',
  local_shell: 'run',
  run_terminal_command: 'run',
  Grep: 'search',
  Glob: 'search',
  LS: 'search',
  grep: 'search',
  list_dir: 'search',
  WebSearch: 'search',
  web_search: 'search',
  WebFetch: 'fetch',
  web_fetch: 'fetch',
};

const CATEGORY_BY_KIND: Readonly<Record<string, ToolCategory>> = {
  read: 'read',
  edit: 'edit',
  delete: 'edit',
  move: 'edit',
  execute: 'run',
  search: 'search',
  fetch: 'fetch',
};

const TOOL_CATEGORIES: readonly ToolCategory[] = ['read', 'edit', 'run', 'search', 'fetch', 'other'];

function categoryOf(message: TranscriptMessage): ToolCategory {
  if (message.edits?.length) return 'edit';
  return CATEGORY_BY_TOOL[message.tool ?? ''] ?? CATEGORY_BY_KIND[message.toolKind ?? ''] ?? 'other';
}

const timeOf = (message: TranscriptMessage) => (message.at ? Date.parse(message.at) : Number.NaN);

function secondsBetween(first: TranscriptMessage | undefined, last: TranscriptMessage | undefined): number | null {
  if (!first || !last) return null;
  const span = timeOf(last) - timeOf(first);
  return Number.isFinite(span) && span >= 1000 ? Math.round(span / 1000) : null;
}

function changedFiles(messages: readonly TranscriptMessage[]): ChangedFile[] {
  const byPath = new Map<string, ChangedFile>();
  for (const edit of messages.filter((message) => !message.failed).flatMap((message) => message.edits ?? [])) {
    const known = byPath.get(edit.path);
    byPath.set(edit.path, known ? { path: edit.path, additions: known.additions + edit.additions, deletions: known.deletions + edit.deletions } : { ...edit });
  }
  return [...byPath.values()];
}

export type ChatBlocksOptions = { focusMode?: boolean };

function turnBlocks(prompt: TranscriptMessage | null, messages: TranscriptMessage[], focusMode: boolean): ChatBlock[] {
  const out: ChatBlock[] = [];
  if (prompt) out.push({ type: 'prompt', key: prompt.key, message: prompt });
  if (!messages.length) return out;
  const first = messages[0]!;
  const model = messages.findLast((message) => message.model)?.model ?? null;
  const body: ChatBlock[] = [];
  let group: ToolCall[] | null = null;
  let subagents: string[] | null = null;
  let answer: TranscriptMessage[] = [];
  function flushAnswer() {
    const first = answer[0];
    if (!first) return;
    const text = answer.map((part) => part.text).join('\n\n');
    if (text.trim()) body.push({ type: 'message', key: first.key, message: { ...first, text }, sourceKeys: answer.map((part) => part.key) });
    answer = [];
  }
  for (const message of messages) {
    if (message.childActivity) continue;
    if (message.thought && focusMode) {
      flushAnswer();
      continue;
    }
    if (message.subagent) {
      if (!subagents) {
        subagents = [];
        body.push({ type: 'subagents', key: `${message.key}:subagents`, callIds: subagents });
      }
      subagents.push(message.subagent.call_id);
      group = null;
      continue;
    }
    subagents = null;
    if (message.callOf && group) {
      const call = group.findLast((entry) => entry.message.key === message.callOf);
      if (call) {
        call.details.push(message);
        continue;
      }
    }
    if (message.tool) {
      if (!group) {
        group = [];
        body.push({ type: 'tools', key: `${message.key}:tools`, calls: group, seconds: null });
      }
      group.push({ message, category: categoryOf(message), details: [] });
      continue;
    }
    group = null;
    if (message.acpAnswerFragment && !message.acpDetail) {
      answer.push(message);
      continue;
    }
    flushAnswer();
    body.push({ type: 'message', key: message.key, message });
  }
  flushAnswer();
  for (const block of body) if (block.type === 'tools') block.seconds = secondsBetween(block.calls[0]?.message, block.calls.at(-1)?.message);
  const files = changedFiles(messages);
  if (files.length) body.push({ type: 'files', key: `${first.key}:files`, files });
  if (body.length) {
    out.push({ type: 'turn', key: `${first.key}:turn`, seconds: secondsBetween(prompt ?? first, messages.at(-1)), model });
    out.push(...body);
  }
  return out;
}

export function chatBlocks(messages: readonly TranscriptMessage[], options: ChatBlocksOptions = {}): ChatBlock[] {
  const focusMode = !!options.focusMode;
  const out: ChatBlock[] = [];
  let prompt: TranscriptMessage | null = null;
  let turn: TranscriptMessage[] = [];
  for (const source of messages) {
    const message = visibleMessage(source);
    if (!message) continue;
    if (isPrompt(message)) {
      out.push(...turnBlocks(prompt, turn, focusMode));
      prompt = message;
      turn = [];
    } else turn.push(message);
  }
  out.push(...turnBlocks(prompt, turn, focusMode));
  return out;
}

export function toolCounts(calls: readonly ToolCall[]): [ToolCategory, number][] {
  const counts = new Map<ToolCategory, number>();
  const edited = new Set<string>();
  for (const call of calls) {
    if (call.category === 'edit' && call.message.edits?.length) {
      if (call.message.failed) continue;
      for (const edit of call.message.edits) edited.add(edit.path);
      counts.set('edit', edited.size);
    } else counts.set(call.category, (counts.get(call.category) ?? 0) + 1);
  }
  return TOOL_CATEGORIES.filter((category) => counts.has(category)).map((category) => [category, counts.get(category)!]);
}

