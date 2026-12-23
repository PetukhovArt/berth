import type { ConversationHit, LoadedChannelMessage } from '../../../entities/session';
import type { QuickItem } from '../../../features/work-tree';
import type { MarkdownEntry } from '../../../shared/lib/markdownFiles';

export const SCOPE_KINDS = ['sessions', 'mr', 'tasks', 'files', 'messages', 'channels', 'actions'] as const;
export const KINDS = ['sessions', 'mr', 'tasks', 'files', 'actions', 'messages', 'channels'] as const;

export type SearchKind = (typeof KINDS)[number];
export type SearchScope = 'all' | (typeof SCOPE_KINDS)[number];
export type SearchAction = { id: string; label: string; category: string; shortcut: string };

export type ConversationRow = { id: string; kind: 'messages'; conversation: ConversationHit };

export type ScopedMarkdownEntry = MarkdownEntry & { worktreeId: string; rootPath: string };

export type SearchRow =
  | { id: string; kind: 'sessions' | 'mr' | 'tasks'; entry: QuickItem }
  | { id: string; kind: 'files'; file: ScopedMarkdownEntry }
  | { id: string; kind: 'actions'; action: SearchAction }
  | ConversationRow
  | { id: string; kind: 'channels'; message: LoadedChannelMessage };

export type SearchGroup = { kind: SearchKind; total: number; rows: readonly SearchRow[]; hidden: number; folded: boolean };

export const entityKindOf = (nodeKind: string): 'sessions' | 'mr' | 'tasks' => {
  if (nodeKind === 'mr') return 'mr';
  return nodeKind === 'issue' ? 'tasks' : 'sessions';
};
