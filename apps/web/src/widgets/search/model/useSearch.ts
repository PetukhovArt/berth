import { computed, shallowRef, watch, type Ref } from 'vue';
import { isSearchableMessageQuery, useLoadedChannelMessages, type ConversationHit } from '../../../entities/session';
import { quickItems, useWorkTree, type QuickItem } from '../../../features/work-tree';
import { readContext } from '../../../shared/lib/commands/context';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { isAvailable, listActions, recentActionIds } from '../../../shared/lib/commands/registry';
import type { Context } from '../../../shared/lib/commands/when';
import { t } from '../../../shared/lib/i18n/i18n';
import type { MarkdownEntry } from '../../../shared/lib/markdownFiles';
import { rank, titleMatches, wordsOf } from './rank';
import { KINDS, SCOPE_KINDS, entityKindOf, type ConversationRow, type SearchAction, type SearchGroup, type SearchKind, type SearchRow, type SearchScope } from './rows';
import { useOpener } from './useOpener';
import { useTranscriptSearch } from './useTranscriptSearch';

type SearchOptions = {
  query: Ref<string>;
  scope: Ref<SearchScope>;
  limit: (kind: SearchKind) => number;
  browse?: boolean;
  files?: Ref<readonly MarkdownEntry[]>;
  context?: Context;
  excludeActions?: readonly string[];
};

const ARCHIVED_KINDS = new Set(['archived', 'archived-external']);

const timeOf = (value: number | string | null | undefined): number => {
  if (value === null || value === undefined) return 0;
  return typeof value === 'number' ? value : Date.parse(value) || 0;
};

const entryTime = (entry: QuickItem): number => entry.at ?? timeOf(entry.node.data?.item?.updated_at ?? entry.node.data?.issue?.updated);

function withoutPlaceholder(items: readonly QuickItem[]): QuickItem[] {
  const placeholder = t('workbench.notInProject');
  const lead = `${placeholder.toLowerCase()} › `;
  return items.map((item) => {
    if (!item.crumbs.includes(placeholder)) return item;
    return { ...item, crumbs: item.crumbs.filter((crumb) => crumb !== placeholder), search: item.search.replace(lead, '') };
  });
}

const conversationKeyOf = (conversation: ConversationHit): string => `${conversation.harness}:${conversation.session}`;

export function useSearch(options: SearchOptions) {
  const { query, scope } = options;
  const { all } = useWorkTree();
  const loadedChannels = useLoadedChannelMessages();
  const actionContext = computed<Context>(() => options.context ?? readContext(null));
  const excludedActions = computed(() => new Set(options.excludeActions ?? []));
  const opener = useOpener(() => words.value, () => actionContext.value);
  const expanded = shallowRef<ReadonlySet<SearchKind>>(new Set());

  const text = computed(() => query.value.trim());
  const words = computed(() => wordsOf(text.value));
  watch([text, scope], () => (expanded.value = new Set()));
  const wantsMessages = computed(() => scope.value === 'all' || scope.value === 'sessions' || scope.value === 'messages');
  const transcripts = useTranscriptSearch(query);
  const items = computed(() => withoutPlaceholder(quickItems(all.value, true)));
  const hasText = computed(() => text.value.length > 0);
  const listing = computed(() => hasText.value || options.browse === true);

  const entityRows = computed(() => {
    const out: Record<'sessions' | 'mr' | 'tasks', SearchRow[]> = { sessions: [], mr: [], tasks: [] };
    if (!listing.value) return out;
    const pool = hasText.value ? items.value : items.value.filter((entry) => !ARCHIVED_KINDS.has(entry.node.kind));
    for (const entry of rank(words.value, pool, (item) => ({ text: item.search, title: item.node.label, at: entryTime(item) }))) {
      const kind = entityKindOf(entry.node.kind);
      out[kind].push({ id: entry.key, kind, entry });
    }
    return out;
  });

  const fileRows = computed<SearchRow[]>(() => {
    if (!hasText.value || scope.value !== 'all') return [];
    return rank(words.value, options.files?.value ?? [], (file) => ({ text: file.rel, title: file.name, at: 0 })).map((file) => ({ id: `file:${file.path}`, kind: 'files', file }));
  });

  const actions = computed<readonly SearchAction[]>(() => {
    const context = actionContext.value;
    const excluded = excludedActions.value;
    return listActions()
      .filter((action) => !excluded.has(action.id) && isAvailable(action, context))
      .map((action) => ({
        id: action.id,
        label: t(action.title),
        category: t(action.category),
        shortcut: shortcutLabel(action.id),
      }));
  });

  const actionRows = computed<SearchRow[]>(() => {
    if (!hasText.value || (scope.value !== 'all' && scope.value !== 'actions')) return [];
    const recent = recentActionIds.value;
    const recency = (id: string) => {
      const at = recent.indexOf(id);
      return at === -1 ? 0 : recent.length - at;
    };
    return rank(words.value, actions.value, (action) => ({
      text: `${action.label} ${action.category} ${action.id}`,
      title: action.label,
      at: recency(action.id),
    })).map((action) => ({ id: `action:${action.id}`, kind: 'actions', action }));
  });

  const channelRows = computed<SearchRow[]>(() => {
    if (!hasText.value) return [];
    return rank(words.value, loadedChannels.value, (message) => ({ text: `${message.content} ${message.authorName} ${message.channel}`, title: message.channel, at: message.createdAt })).map((message) => ({
      id: `channel:${message.channel}:${message.seq}`,
      kind: 'channels',
      message,
    }));
  });

  const messageRows = computed<ConversationRow[]>(() => {
    const conversations = transcripts.result.value?.conversations ?? [];
    const named = conversations.filter((conversation) => titleMatches(words.value, opener.hitTitle(conversation)));
    const rest = conversations.filter((conversation) => !named.includes(conversation));
    return [...named, ...rest].map((conversation) => ({ id: `message:${conversationKeyOf(conversation)}`, kind: 'messages', conversation }));
  });

  const allRows = computed<Record<SearchKind, readonly SearchRow[]>>(() => ({ ...entityRows.value, files: fileRows.value, actions: actionRows.value, messages: messageRows.value, channels: channelRows.value }));

  const counts = computed(() => Object.fromEntries(KINDS.map((kind) => [kind, kind === 'messages' ? (transcripts.result.value?.total ?? 0) : allRows.value[kind].length])) as Record<SearchKind, number>);

  function chipCount(id: SearchScope): number | undefined {
    if (!hasText.value) return undefined;
    if (id === 'all') return total.value;
    if (id === 'messages' && transcripts.result.value === null) return undefined;
    return counts.value[id];
  }

  const capped = (kind: SearchKind, rows: readonly SearchRow[]) => (expanded.value.has(kind) ? rows : rows.slice(0, options.limit(kind)));

  const folds = computed(() => {
    const into = new Map<string, ConversationRow>();
    const claimed = new Set<string>();
    const conversations = new Map(messageRows.value.map((row) => [conversationKeyOf(row.conversation), row]));
    for (const row of allRows.value.sessions) {
      if (row.kind !== 'sessions') continue;
      const key = opener.conversationKeyOf(row.entry.node);
      const conversation = key ? conversations.get(key) : undefined;
      if (!conversation || claimed.has(conversation.id)) continue;
      into.set(row.id, conversation);
      claimed.add(conversation.id);
    }
    return { into, claimed };
  });

  const total = computed(() => SCOPE_KINDS.reduce((sum, kind) => sum + counts.value[kind], 0) - folds.value.claimed.size);

  const leadOf = (group: SearchGroup | undefined): [number, number] | null => {
    const row = group?.rows[0];
    if (row?.kind === 'sessions') return [titleMatches(words.value, row.entry.node.label) ? 1 : 0, entryTime(row.entry)];
    if (row?.kind === 'messages') return [titleMatches(words.value, opener.hitTitle(row.conversation)) ? 1 : 0, timeOf(row.conversation.at)];
    return null;
  };

  function newestFirst(list: SearchGroup[]): SearchGroup[] {
    const sessions = list.findIndex((group) => group.kind === 'sessions');
    const messages = list.findIndex((group) => group.kind === 'messages');
    const moved = list[messages];
    const a = leadOf(list[sessions]);
    const b = leadOf(moved);
    if (!moved || !a || !b || b[0] < a[0] || (b[0] === a[0] && b[1] <= a[1])) return list;
    const out = list.filter((_, at) => at !== messages);
    out.splice(sessions, 0, moved);
    return out;
  }

  const groups = computed<SearchGroup[]>(() =>
    newestFirst(
      KINDS.filter((kind) => scope.value === 'all' || scope.value === kind).flatMap((kind) => {
        const unfolded = kind === 'messages' && scope.value !== 'messages';
        const rows = unfolded ? messageRows.value.filter((row) => !folds.value.claimed.has(row.id)) : allRows.value[kind];
        if (!rows.length) return [];
        const shown = capped(kind, rows);
        const total = kind === 'messages' ? counts.value.messages - (unfolded ? folds.value.claimed.size : 0) : rows.length;
        return [{ kind, total, rows: shown, hidden: rows.length - shown.length, folded: unfolded && folds.value.claimed.size > 0 }];
      }),
    ),
  );

  const rows = computed(() => groups.value.flatMap((group) => group.rows));
  const tooShort = computed(() => wantsMessages.value && hasText.value && !isSearchableMessageQuery(text.value));
  const waiting = computed(() => wantsMessages.value && transcripts.busy.value && transcripts.result.value === null);
  const messageError = computed(() => (wantsMessages.value ? transcripts.error.value : null));
  const nothing = computed(() => rows.value.length === 0 && !(wantsMessages.value && transcripts.busy.value) && !messageError.value);
  const progress = computed(() => {
    const found = wantsMessages.value ? transcripts.result.value : null;
    return found && (found.remote || found.indexed < found.total_files) ? found : null;
  });

  function showAll(kind: SearchKind) {
    expanded.value = new Set(expanded.value).add(kind);
  }

  function choose(row: SearchRow | undefined, messageKey?: string): boolean {
    if (!row || opener.blockedReason(row)) return false;
    opener.open(row, messageKey);
    return true;
  }

  return {
    text,
    chipCount,
    total,
    groups,
    rows,
    tooShort,
    searching: waiting,
    nothing,
    progress,
    messageError,
    retryMessages: transcripts.retry,
    showAll,
    groupLabel: (group: SearchGroup): string => (group.folded ? t('search.otherConversations') : t(`search.scope.${group.kind}`)),
    foldedInto: (row: SearchRow): ConversationRow | undefined => (scope.value === 'messages' ? undefined : folds.value.into.get(row.id)),
    choose,
    hitTitle: opener.hitTitle,
    blockedReason: opener.blockedReason,
  };
}
