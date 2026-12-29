import { computed, shallowRef, watch, type Ref } from 'vue';
import { isSearchableMessageQuery, useBerth, useLoadedChannelMessages, useOpenWorkspace, useSessionDock, useSessionStates, type ConversationHit, type WorktreeNode } from '../../../entities/session';
import { quickItems, useWorkTree, type QuickItem } from '../../../features/work-tree';
import { readContext } from '../../../shared/lib/commands/context';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { isAvailable, listActions, recentActionIds } from '../../../shared/lib/commands/registry';
import type { Context } from '../../../shared/lib/commands/when';
import { t } from '../../../shared/lib/i18n/i18n';
import { listWorktreeMarkdown } from '../../../shared/lib/markdownFiles';
import { useDock } from '../../../shared/model/dock';
import { searchFocus } from './panel';
import { rank, tierOf, wordsOf, type MatchTier } from './rank';
import { KINDS, SCOPE_KINDS, entityKindOf, type ConversationRow, type ScopedMarkdownEntry, type SearchAction, type SearchGroup, type SearchKind, type SearchRow, type SearchScope } from './rows';
import { useOpener } from './useOpener';
import { useTranscriptSearch } from './useTranscriptSearch';

type SearchOptions = {
  query: Ref<string>;
  scope: Ref<SearchScope>;
  limit: (kind: SearchKind) => number;
  browse?: boolean;
  context?: Context;
  excludeActions?: readonly string[];
};

const SCOPES: readonly SearchScope[] = ['all', ...SCOPE_KINDS];
const GROUP_PRIORITY: readonly SearchKind[] = ['actions', 'sessions', 'mr', 'tasks', 'files', 'messages', 'channels'];
const SESSION_PRIORITY: Readonly<Record<string, number>> = { session: 3, external: 2, 'ended-session': 1, archived: 0, 'archived-external': 0 };
const lastWorktreeId = shallowRef<string | null>(null);

const groupPriorityOf = (kind: SearchKind): number => GROUP_PRIORITY.indexOf(kind);

const entryKeyOf = (entry: QuickItem): string | undefined => {
  if (entry.node.data?.issue) return entry.node.data.issue.key;
  if (entry.node.data?.item) return String(entry.node.data.item.number);
  return undefined;
};

const timeOf = (value: number | string | null | undefined): number => {
  if (value === null || value === undefined) return 0;
  return typeof value === 'number' ? value : Date.parse(value) || 0;
};

const entryTime = (entry: QuickItem): number => entry.at ?? timeOf(entry.node.data?.item?.updated_at ?? entry.node.data?.issue?.updated);
const manualPriority = (entry: QuickItem): number => Number(entry.node.data?.session?.creationSource === 'manual');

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
  const berth = useBerth();
  const dock = useDock();
  const sessionDock = useSessionDock();
  const states = useSessionStates();
  const openWorkspace = useOpenWorkspace();
  const { all } = useWorkTree();
  const loadedChannels = useLoadedChannelMessages();
  const loadedFiles = shallowRef<readonly ScopedMarkdownEntry[]>([]);
  let filesRequestId = 0;
  let loadedForKey: string | null = null;
  const actionContext = computed<Context>(() => options.context ?? readContext(null));
  const excludedActions = computed(() => new Set(options.excludeActions ?? []));

  watch(
    sessionDock.activeWorktree,
    (worktree) => {
      if (worktree) lastWorktreeId.value = worktree.id;
    },
    { immediate: true },
  );

  const findTreeWorktree = (id: string | null | undefined): WorktreeNode | null => {
    if (!id) return null;
    for (const workspace of berth?.tree.value ?? []) {
      for (const project of workspace.projects) {
        for (const worktree of project.worktrees) {
          if (worktree.id === id) return worktree;
        }
      }
    }
    return null;
  };

  const targetWorktree = computed<WorktreeNode | null>(() => {
    if (sessionDock.activeWorktree.value) return sessionDock.activeWorktree.value;
    const remembered = findTreeWorktree(lastWorktreeId.value);
    if (remembered) return remembered;
    for (const panelId of [...dock.shown.value, ...dock.openPanelIds.value]) {
      const fromPanel = findTreeWorktree(sessionDock.paths.value.get(panelId)?.worktree.id);
      if (fromPanel) return fromPanel;
    }
    const tree = berth?.tree.value ?? [];
    const workspace = tree.find((entry) => entry.id === openWorkspace.value) ?? tree[0];
    const project = workspace?.projects[0];
    return project?.worktrees.find((entry) => entry.main) ?? project?.worktrees[0] ?? null;
  });

  watch(
    [() => targetWorktree.value?.id ?? null, () => targetWorktree.value?.path ?? null, searchFocus],
    async ([worktreeId, path]) => {
      const requestId = ++filesRequestId;
      const key = worktreeId && path ? `${worktreeId}\0${path}` : null;
      if (loadedForKey !== key) {
        loadedFiles.value = [];
        loadedForKey = key;
      }
      if (!worktreeId || !path) return;
      try {
        const next = await listWorktreeMarkdown(path);
        if (requestId === filesRequestId) {
          loadedFiles.value = next.map((file) => ({ ...file, worktreeId, rootPath: path }));
        }
      } catch {
        if (requestId === filesRequestId) loadedFiles.value = [];
      }
    },
    { immediate: true },
  );

  const opener = useOpener(
    () => words.value,
    () => actionContext.value,
  );
  const expanded = shallowRef<ReadonlySet<SearchKind>>(new Set());

  const text = computed(() => query.value.trim());
  const words = computed(() => wordsOf(text.value));
  const normalizedQuery = computed(() => words.value.join(' '));
  watch([text, scope], () => (expanded.value = new Set()));
  const wantsMessages = computed(() => scope.value === 'all' || scope.value === 'sessions' || scope.value === 'messages');
  const openChannelsOnly = computed(() => scope.value === 'channels');
  const transcripts = useTranscriptSearch(query);
  const hasText = computed(() => text.value.length > 0);
  const items = computed(() => withoutPlaceholder(quickItems(all.value, hasText.value, states.value)));
  const listing = computed(() => hasText.value || options.browse === true);

  const entityRows = computed(() => {
    const out: Record<'sessions' | 'mr' | 'tasks', Extract<SearchRow, { entry: QuickItem }>[]> = { sessions: [], mr: [], tasks: [] };
    if (!listing.value) return out;
    for (const { item: entry } of rank(words.value, items.value, (item) => ({
      text: item.search,
      title: item.node.label,
      at: entryTime(item),
      priority: SESSION_PRIORITY[item.node.kind] ?? 0,
      key: entryKeyOf(item),
    }))) {
      const kind = entityKindOf(entry.node.kind);
      out[kind].push({ id: entry.key, kind, entry });
    }
    return out;
  });

  const fileRows = computed<SearchRow[]>(() => {
    if (!hasText.value && !(options.browse && scope.value === 'files')) return [];
    return rank(words.value, loadedFiles.value, (file) => ({ text: file.rel, title: file.name, at: 0 })).map(({ item: file }) => ({ id: `file:${file.path}`, kind: 'files', file }));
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
    if (!hasText.value && !(options.browse && scope.value === 'actions')) return [];
    const recent = recentActionIds.value;
    const recency = (id: string) => {
      const at = recent.indexOf(id);
      return at === -1 ? 0 : recent.length - at;
    };
    return rank(words.value, actions.value, (action) => ({
      text: `${action.label} ${action.category} ${action.id}`,
      title: action.label,
      at: recency(action.id),
      key: action.id,
    })).map(({ item: action }) => ({ id: `action:${action.id}`, kind: 'actions', action }));
  });

  const channelRows = computed<SearchRow[]>(() => {
    if (!hasText.value && !(options.browse && scope.value === 'channels')) return [];
    return rank(words.value, loadedChannels.value, (message) => ({ text: `${message.content} ${message.authorName} ${message.channel}`, title: message.channel, at: message.createdAt })).map(({ item: message }) => ({
      id: `channel:${message.channel}:${message.seq}`,
      kind: 'channels',
      message,
    }));
  });

  const messageRows = computed<ConversationRow[]>(() => {
    const conversations = transcripts.result.value?.conversations ?? [];
    const tiered = conversations.map((conversation) => ({
      conversation,
      tier: tierOf(words.value, normalizedQuery.value, opener.hitTitle(conversation)),
    }));
    return tiered
      .sort((a, b) => b.tier - a.tier)
      .map(({ conversation }) => ({ id: `message:${conversationKeyOf(conversation)}`, kind: 'messages', conversation }));
  });

  const allRows = computed<Record<SearchKind, readonly SearchRow[]>>(() => ({ ...entityRows.value, files: fileRows.value, actions: actionRows.value, messages: messageRows.value, channels: channelRows.value }));

  const counts = computed(() => Object.fromEntries(KINDS.map((kind) => [kind, kind === 'messages' ? (transcripts.result.value?.total ?? 0) : allRows.value[kind].length])) as Record<SearchKind, number>);

  function chipCount(id: SearchScope): number | undefined {
    if (!hasText.value) return undefined;
    if (id === 'all') return total.value;
    if (id === 'messages' && transcripts.result.value === null) return undefined;
    return counts.value[id];
  }

  const scopeOptions = computed(() =>
    SCOPES.map((id) => ({
      value: id,
      label: t(`search.scope.${id}`),
      count: chipCount(id),
      title: id === 'channels' ? t('search.openChannelsOnly') : undefined,
    })).filter((option) => option.count !== 0 || option.value === 'all' || option.value === scope.value),
  );

  const scopeModel = computed<string>({
    get: () => scope.value,
    set: (value: string) => {
      scope.value = SCOPES.find((id) => id === value) ?? 'all';
    },
  });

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

  const rowTier = (row: SearchRow | undefined): MatchTier => {
    if (!row || !words.value.length) return 0;
    const query = normalizedQuery.value;
    switch (row.kind) {
      case 'actions':
        return tierOf(words.value, query, row.action.label, row.action.id);
      case 'files':
        return tierOf(words.value, query, row.file.name);
      case 'messages':
        return tierOf(words.value, query, opener.hitTitle(row.conversation));
      case 'channels':
        return tierOf(words.value, query, row.message.channel);
      case 'sessions':
      case 'mr':
      case 'tasks':
        return tierOf(words.value, query, row.entry.node.label, entryKeyOf(row.entry));
    }
  };

  const groups = computed<SearchGroup[]>(() =>
    GROUP_PRIORITY.filter((kind) => scope.value === 'all' || scope.value === kind)
      .flatMap((kind) => {
        const unfolded = kind === 'messages' && scope.value !== 'messages';
        const rows = unfolded ? messageRows.value.filter((row) => !folds.value.claimed.has(row.id)) : allRows.value[kind];
        if (!rows.length) return [];
        const ordered =
          kind === 'sessions' && hasText.value
            ? [...entityRows.value.sessions].sort((a, b) => manualPriority(b.entry) - manualPriority(a.entry) || entryTime(b.entry) - entryTime(a.entry))
            : rows;
        const shown = capped(kind, ordered);
        const total = kind === 'messages' ? counts.value.messages - (unfolded ? folds.value.claimed.size : 0) : rows.length;
        return [{ group: { kind, total, rows: shown, hidden: rows.length - shown.length, folded: unfolded && folds.value.claimed.size > 0 }, tier: rowTier(rows[0]) }];
      })
      .sort((a, b) => b.tier - a.tier || groupPriorityOf(a.group.kind) - groupPriorityOf(b.group.kind))
      .map((entry) => entry.group),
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
    scopeOptions,
    scopeModel,
    total,
    groups,
    rows,
    tooShort,
    openChannelsOnly,
    searching: waiting,
    nothing,
    progress,
    messageError,
    retryMessages: transcripts.retry,
    showAll,
    groupLabel: (group: SearchGroup): string => {
      if (group.folded) return t('search.otherConversations');
      if (group.kind === 'channels') return t('search.channelsGroup');
      return t(`search.scope.${group.kind}`);
    },
    foldedInto: (row: SearchRow): ConversationRow | undefined => (scope.value === 'messages' ? undefined : folds.value.into.get(row.id)),
    choose,
    hitTitle: opener.hitTitle,
    blockedReason: opener.blockedReason,
  };
}
