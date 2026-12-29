<script setup lang="ts">
import { computed } from 'vue';
import { Archive, FileText, GitPullRequest, MessageSquare, Ticket, Zap } from '../../../shared/ui/icons';
import { markedSegments, revealFirstMatch, stripMarks, wholeWordStart, wordSegments } from '../../../shared/lib/segments';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VRowButton, vTooltip } from '../../../shared/ui/kit';
import { HarnessIcon, StatusIcon, useBerth, useSessionStates } from '../../../entities/session';
import { pipelineTone } from '../../../entities/merge-request';
import type { ConversationRow, SearchRow } from '../model/rows';
import Highlighted from './Highlighted.vue';

const props = defineProps<{ row: SearchRow; query: string; current: boolean; blocked: string | null; heading: string; testid: string; folded?: ConversationRow; compact?: boolean }>();
const emit = defineEmits<{ open: []; hover: []; openConversation: [key: string] }>();

const SNIPPETS_SHOWN = 2;
const { t, formatDate } = useI18n();
const berth = useBerth();
const states = useSessionStates();

const date = (value: number | string | null | undefined) => {
  if (!value) return null;
  const time = typeof value === 'number' ? value : Date.parse(value);
  return Number.isNaN(time) ? null : formatDate(time);
};

const entity = computed(() => {
  const { row } = props;
  if (row.kind !== 'sessions' && row.kind !== 'mr' && row.kind !== 'tasks') return null;
  const { node, agent, at } = row.entry;
  const data = node.data;
  const session = data?.session;
  const external = data?.external;
  const provider = session && 'Agent' in session.ref ? berth?.entities.value.agents.get(session.ref.Agent)?.acp_provider : undefined;
  const status = session ? (states.value.get(session.key)?.status ?? session.status) : external ? (states.value.get(node.id)?.status ?? external.status) : undefined;
  const archived = node.kind === 'archived' || node.kind === 'archived-external';
  return {
    status,
    unseen: session?.unseen ?? false,
    ended: node.kind === 'ended-session',
    archived,
    providerMark: data?.providerMark ?? data?.linked?.harness ?? external?.harness ?? provider ?? session?.limitKind ?? session?.kind,
    agent: agent ?? external?.harness,
    pipeline: data?.item && data.item.pipeline !== 'none' ? pipelineTone(data.item.pipeline) : null,
    date: date(at ?? data?.item?.updated_at ?? data?.issue?.updated),
  };
});

const conversation = computed(() => {
  const { row } = props;
  const source = row.kind === 'messages' ? row : props.folded;
  if (!source) return null;
  const { conversation: found } = source;
  const own = row.kind === 'messages';
  const shown = props.compact ? (own ? 1 : 0) : own ? SNIPPETS_SHOWN : 1;
  const project = found.cwd?.split(/[\\/]/).findLast(Boolean);
  return {
    crumbs: [project, found.branch].filter((crumb): crumb is string => Boolean(crumb)),
    matches: t('search.matches', { count: found.matches }),
    date: date(found.at),
    snippets: found.snippets.slice(0, shown).map((message) => ({
      key: message.key,
      segments: revealFirstMatch(markedSegments(wholeWordStart(message.snippet))),
      plain: stripMarks(message.snippet),
      role: message.role === 'user' ? t('search.role.user') : t('search.role.assistant'),
    })),
  };
});

const summary = computed(() => {
  const { row } = props;
  switch (row.kind) {
    case 'files':
      return { title: row.file.name, crumbs: [row.file.rel.slice(0, -row.file.name.length).replace(/[\\/]$/, '')] };
    case 'actions':
      return { title: row.action.label, crumbs: [row.action.category] };
    case 'channels':
      return {
        title: row.message.content.replace(/\s+/g, ' ').trim(),
        crumbs: [`#${row.message.channel}`, row.message.authorName],
        date: date(row.message.createdAt),
      };
    case 'messages':
      return { title: props.heading, crumbs: conversation.value?.crumbs ?? [], agent: row.conversation.harness, date: conversation.value?.date };
    default:
      return { title: row.entry.node.label, crumbs: row.entry.crumbs, agent: entity.value?.agent, date: entity.value?.date };
  }
});

const context = computed(() => [...new Set(summary.value.crumbs.filter((crumb) => crumb && crumb !== summary.value.title))].slice(-2));
const tooltip = computed(() => {
  const { title, crumbs, agent, date } = summary.value;
  return [props.blocked, title, ...crumbs, agent, date, conversation.value?.matches].filter(Boolean).join('\n');
});
</script>

<template>
  <li
    class="result"
    role="option"
    :data-testid="testid"
    :data-kind="row.kind"
    :data-session-id="row.kind === 'sessions' ? row.entry.node.data?.session?.id : undefined"
    :data-action-id="row.kind === 'actions' ? row.action.id : undefined"
    :aria-selected="current"
    :aria-disabled="blocked !== null"
    :data-current="current"
    :data-blocked="blocked !== null"
    @pointermove="emit('hover')"
    @click="emit('open')"
  >
    <span class="summary" v-tooltip="tooltip">
      <span class="icons">
        <Archive v-if="entity?.archived" :size="14" />
        <StatusIcon v-else-if="entity?.ended" tone="ended" />
        <StatusIcon v-else-if="row.kind === 'sessions'" :status="entity?.status" :unseen="entity?.unseen ?? false" />
        <GitPullRequest v-else-if="row.kind === 'mr'" :size="14" />
        <Ticket v-else-if="row.kind === 'tasks'" :size="14" />
        <FileText v-else-if="row.kind === 'files'" :size="14" />
        <Zap v-else-if="row.kind === 'actions'" :size="14" />
        <HarnessIcon v-else-if="row.kind === 'messages'" :harness="row.conversation.harness" :size="14" />
        <MessageSquare v-else :size="14" />
        <HarnessIcon v-if="row.kind === 'sessions' && entity?.providerMark" :harness="entity.providerMark" :size="14" />
      </span>
      <span class="line vr-truncate"><Highlighted :segments="revealFirstMatch(wordSegments(summary.title, query))" /></span>
      <span v-if="context.length || entity?.pipeline || row.kind === 'actions'" class="place">
        <span v-for="crumb in context" :key="crumb" class="vr-truncate"><Highlighted :segments="wordSegments(crumb, query)" /></span>
        <StatusIcon v-if="entity?.pipeline" :tone="entity.pipeline" />
        <kbd v-if="row.kind === 'actions' && row.action.shortcut" class="vr-key-hint">{{ row.action.shortcut }}</kbd>
      </span>
    </span>
    <VRowButton v-for="snippet in conversation?.snippets" :key="snippet.key" density="compact" class="snippet" data-testid="search-snippet" @click.stop="emit('openConversation', snippet.key)">
      <template #leading><span class="role">{{ snippet.role }}</span></template>
      <span v-tooltip="snippet.plain"><Highlighted :segments="snippet.segments" /></span>
    </VRowButton>
  </li>
</template>

<style scoped>
.result {
  --icon-width: 16px;
  container: result / inline-size;
  display: block;
  padding-inline: var(--vr-space-3);
  color: var(--vr-color-text-muted);
  cursor: pointer;
  border-radius: var(--vr-radius-md);
}

.result[data-kind='sessions'] {
  --icon-width: calc(30px + var(--vr-space-1));
}

.result[data-current='true'] {
  background: var(--vr-color-nav-active);
}

.result[data-blocked='true'] {
  cursor: not-allowed;
  opacity: 0.55;
}

.summary {
  display: grid;
  grid-template-columns: var(--icon-width) minmax(0, 1fr) fit-content(40%);
  align-items: center;
  column-gap: var(--vr-space-2);
  min-height: var(--vr-size-row);
}

.icons {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  color: var(--vr-color-text-subtle);
}

.line {
  color: var(--vr-color-text);
  font-size: var(--vr-font-size-sm);
}

.place {
  display: flex;
  align-items: center;
  gap: var(--vr-space-3);
  min-width: 0;
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
}

.vr-key-hint {
  flex: none;
  font-family: var(--vr-font-mono);
  white-space: nowrap;
}

.result .snippet {
  --snippet-indent: calc(var(--icon-width) + var(--vr-space-2));
  width: calc(100% - var(--snippet-indent));
  padding-inline: 0;
  margin-inline-start: var(--snippet-indent);
  color: var(--vr-color-text-muted);
}

.role {
  color: var(--vr-color-text-subtle);
}

@container result (width < 440px) {
  .summary {
    grid-template-columns: var(--icon-width) minmax(0, 1fr);
    padding-block: var(--vr-space-1);
  }

  .place {
    grid-column: 2;
  }
}
</style>
