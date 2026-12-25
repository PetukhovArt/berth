import DAEMON_DEFAULTS from '../../../../../../crates/berth-core/daemon-defaults.json';
import type { MessageKey } from '../../lib/i18n/i18n';
import { isMac } from '../../lib/platform';
import { tr, type PlainKey } from '../../lib/i18n/translate';

type Category = 'factory' | 'appearance' | 'terminal' | 'sessions' | 'voice' | 'providers' | 'router' | 'internal' | 'connectors' | 'chat' | 'team' | 'remote' | 'app' | 'keymap' | 'notifications';
export type SettingsGroupId = 'workspace' | 'agents' | 'integrations' | 'system';
export type SettingScope = 'client' | 'host' | 'daemon' | 'agentKind' | 'workspace' | 'org' | 'orgWorkspace';
export type SettingSectionId = 'chat' | 'worktrees' | 'merge-requests' | 'lifecycle' | 'agents' | 'channels' | 'tasks';
type Option = { readonly value: string; readonly label: MessageKey };
const DEFAULT_AGENT_KIND_OPTIONS = [
  { value: 'claude', label: 'settings.def.sessionsDefaultKind.claude' },
  { value: 'codex', label: 'settings.def.sessionsDefaultKind.codex' },
  { value: 'grok', label: 'settings.def.sessionsDefaultKind.grok' },
  { value: 'antigravity', label: 'settings.def.sessionsDefaultKind.antigravity' },
] as const satisfies readonly Option[];

export type DefaultAgentKind = (typeof DEFAULT_AGENT_KIND_OPTIONS)[number]['value'];
export type AgentKindDefault = Readonly<{ model?: string; effort?: string }>;
type AgentKindDefaults = Readonly<Partial<Record<DefaultAgentKind, AgentKindDefault>>>;
type ProfileDefaults = Readonly<Partial<Record<string, AgentKindDefault>>>;

type Base = {
  readonly label: MessageKey;
  readonly description: MessageKey;
  readonly category: Category;
  readonly scope: SettingScope;
  readonly restart?: true;
  readonly section?: SettingSectionId;
  readonly legacyCategory?: MessageKey;
  readonly synonyms?: string;
};
type BooleanDef = Base & { readonly type: 'boolean'; readonly default: boolean };
type NumberDef = Base & { readonly type: 'number'; readonly default: number; readonly min: number; readonly max: number; readonly step: number };
type StringDef = Base & { readonly type: 'string'; readonly default: string; readonly placeholder?: MessageKey };
type EnumDef = Base & { readonly type: 'enum'; readonly default: string; readonly options: readonly Option[] };
type MapDef = Base & { readonly type: 'map'; readonly default: Readonly<Record<string, string>>; readonly placeholder?: MessageKey };
type AgentKindDefaultsDef = Base & { readonly type: 'agent-kind-defaults'; readonly default: AgentKindDefaults };
type ProfileDefaultsDef = Base & { readonly type: 'profile-defaults'; readonly default: ProfileDefaults };
export type SettingDef = BooleanDef | NumberDef | StringDef | EnumDef | MapDef | AgentKindDefaultsDef | ProfileDefaultsDef;

export const CATEGORY_GROUPS = [
  { id: 'workspace', label: 'settings.group.workspace' },
  { id: 'agents', label: 'settings.group.agents' },
  { id: 'integrations', label: 'settings.group.integrations' },
  { id: 'system', label: 'settings.group.system' },
] as const satisfies readonly { readonly id: SettingsGroupId; readonly label: MessageKey }[];

export const CATEGORIES = [
  { id: 'appearance', label: 'settings.category.appearance', group: 'workspace' },
  { id: 'sessions', label: 'settings.category.sessions', group: 'workspace' },
  { id: 'terminal', label: 'settings.category.terminal', group: 'workspace' },
  { id: 'voice', label: 'voice.category', group: 'workspace' },
  { id: 'notifications', label: 'settings.category.notifications', group: 'workspace' },
  { id: 'providers', label: 'settings.category.providers', group: 'agents' },
  { id: 'router', label: 'settings.category.router', group: 'agents' },
  { id: 'factory', label: 'factory.title', group: 'agents' },
  { id: 'connectors', label: 'settings.category.connectors', group: 'integrations' },
  { id: 'chat', label: 'settings.category.chat', group: 'integrations' },
  { id: 'remote', label: 'remote.category', group: 'integrations' },
  { id: 'team', label: 'hub.category', group: 'system' },
  { id: 'keymap', label: 'settings.category.keymap', group: 'system' },
  { id: 'app', label: 'settings.category.app', group: 'system' },
] as const satisfies readonly { readonly id: Category; readonly label: MessageKey; readonly group: SettingsGroupId }[];

const FALLBACK_MONO = "'JetBrains Mono Variable', 'JetBrains Mono', Consolas, monospace";
const monoFont = getComputedStyle(document.documentElement).getPropertyValue('--vr-font-mono').trim() || FALLBACK_MONO;

export const SETTINGS = {
  theme: {
    type: 'enum',
    default: 'dark',
    label: 'settings.def.theme.label',
    description: 'settings.def.theme.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'dark light system color scheme тема палитра',
    options: [
      { value: 'dark', label: 'settings.def.theme.dark' },
      { value: 'light', label: 'settings.def.theme.light' },
      { value: 'system', label: 'settings.def.theme.system' },
    ],
  },
  'ui.language': {
    type: 'enum',
    default: 'en',
    label: 'settings.def.language.label',
    description: 'settings.def.language.description',
    category: 'app',
    scope: 'client',
    legacyCategory: 'settings.category.appearance',
    synonyms: 'locale lang translation язык локаль',
    options: [
      { value: 'en', label: 'common.language.en' },
      { value: 'ru', label: 'common.language.ru' },
    ],
  },
  'ui.time_format': {
    type: 'enum',
    default: 'system',
    label: 'settings.def.timeFormat.label',
    description: 'settings.def.timeFormat.description',
    category: 'app',
    scope: 'client',
    synonyms: 'time clock 24h 12h am pm iso utc формат время часы',
    options: [
      { value: 'system', label: 'settings.def.timeFormat.system' },
      { value: '24h', label: 'settings.def.timeFormat.h24' },
      { value: '12h', label: 'settings.def.timeFormat.h12' },
      { value: 'iso_utc', label: 'settings.def.timeFormat.isoUtc' },
    ],
  },
  'ui.font_size': {
    type: 'number',
    default: 14,
    label: 'settings.def.fontSize.label',
    description: 'settings.def.fontSize.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'text size font шрифт размер',
    min: 12,
    max: 20,
    step: 1,
  },
  'ui.phone_font_size': {
    type: 'number',
    default: 16,
    label: 'settings.def.phoneFontSize.label',
    description: 'settings.def.phoneFontSize.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'mobile text size font телефон шрифт',
    min: 12,
    max: 20,
    step: 1,
  },
  'chat.phone_zoom': {
    type: 'number',
    default: 100,
    label: 'settings.def.phoneChatZoom.label',
    description: 'settings.def.phoneChatZoom.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'mobile zoom scale text телефон масштаб',
    min: 50,
    max: 200,
    step: 10,
  },
  'chat.zoom': {
    type: 'number',
    default: 100,
    label: 'settings.def.chatZoom.label',
    description: 'settings.def.chatZoom.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'zoom scale text размер масштаб',
    min: 50,
    max: 200,
    step: 10,
  },
  'ui.animations': {
    type: 'boolean',
    default: true,
    label: 'settings.def.animations.label',
    description: 'settings.def.animations.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'motion transitions reduce анимация движение',
  },
  'ui.mobile_gradient': {
    type: 'enum',
    default: 'soft',
    label: 'settings.def.mobileGradient.label',
    description: 'settings.def.mobileGradient.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'gradient glow background desktop mobile blur градиент фон свечение десктоп мобильный',
    options: [
      { value: 'soft', label: 'settings.def.mobileGradient.soft' },
      { value: 'vivid', label: 'settings.def.mobileGradient.vivid' },
      { value: 'off', label: 'settings.def.mobileGradient.off' },
    ],
  },
  'ui.statusAnimation': {
    type: 'enum',
    default: 'ripple',
    label: 'settings.def.statusAnimation.label',
    description: 'settings.def.statusAnimation.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'spinner blink ripple анимация статус',
    options: [
      { value: 'ripple', label: 'settings.def.statusAnimation.ripple' },
      { value: 'blink', label: 'settings.def.statusAnimation.blink' },
      { value: 'row', label: 'settings.def.statusAnimation.row' },
    ],
  },
  'workbench.tabs': {
    type: 'enum',
    default: 'scroll',
    label: 'settings.def.tabs.label',
    description: 'settings.def.tabs.description',
    category: 'appearance',
    scope: 'client',
    synonyms: 'tab bar layout scroll wrap вкладки',
    options: [
      { value: 'scroll', label: 'settings.def.tabs.scroll' },
      { value: 'wrap', label: 'settings.def.tabs.wrap' },
      { value: 'projects', label: 'settings.def.tabs.projects' },
    ],
  },
  'window.closeToTray': {
    type: 'boolean',
    default: false,
    label: 'settings.def.closeToTray.label',
    description: 'settings.def.closeToTray.description',
    category: 'app',
    scope: 'client',
    synonyms: 'minimize tray background close трей сворачивать',
  },
  'app.launchAtLogin': {
    type: 'boolean',
    default: false,
    label: 'settings.def.launchAtLogin.label',
    description: 'settings.def.launchAtLogin.description',
    category: 'app',
    scope: 'client',
    synonyms: 'startup autostart boot login автозапуск старт',
  },
  'app.externalEditor': {
    type: 'enum',
    default: 'system',
    label: 'settings.def.externalEditor.label',
    description: 'settings.def.externalEditor.description',
    category: 'app',
    scope: 'client',
    synonyms: 'notepad editor open file редактор',
    options: [
      { value: 'system', label: 'settings.def.externalEditor.system' },
      { value: 'notepad++', label: 'settings.def.externalEditor.notepadPlusPlus' },
    ],
  },
  'app.openLinks': {
    type: 'enum',
    default: 'berth',
    label: 'settings.def.openLinks.label',
    description: 'settings.def.openLinks.description',
    category: 'app',
    scope: 'client',
    synonyms: 'open links markdown html browser viewer system ссылки открывать браузер',
    options: [
      { value: 'berth', label: 'settings.def.openLinks.berth' },
      { value: 'system', label: 'settings.def.openLinks.system' },
    ],
  },
  'notifications.needsFeedback': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyNeedsFeedback.label',
    description: 'settings.def.notifyNeedsFeedback.description',
    category: 'notifications',
    scope: 'client',
    section: 'agents',
    synonyms: 'alert toast push permission question уведомление',
  },
  'notifications.finished': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyFinished.label',
    description: 'settings.def.notifyFinished.description',
    category: 'notifications',
    scope: 'client',
    section: 'agents',
    synonyms: 'alert toast push done completed уведомление',
  },
  'notifications.crashed': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyCrashed.label',
    description: 'settings.def.notifyCrashed.description',
    category: 'notifications',
    scope: 'client',
    section: 'agents',
    synonyms: 'alert toast push error fail уведомление',
  },
  'notifications.limit': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyLimit.label',
    description: 'settings.def.notifyLimit.description',
    category: 'notifications',
    scope: 'client',
    section: 'agents',
    synonyms: 'alert toast push quota usage лимит уведомление',
  },
  'notifications.channelQuestion': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyChannelQuestion.label',
    description: 'settings.def.notifyChannelQuestion.description',
    category: 'notifications',
    scope: 'client',
    section: 'channels',
    synonyms: 'alert toast push approval channel канал вопрос',
  },
  'notifications.reviewRequested': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyReviewRequested.label',
    description: 'settings.def.notifyReviewRequested.description',
    category: 'notifications',
    scope: 'client',
    section: 'merge-requests',
    synonyms: 'mr pr review alert push ревью',
  },
  'notifications.reviewQueued': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyReviewQueued.label',
    description: 'settings.def.notifyReviewQueued.description',
    category: 'notifications',
    scope: 'client',
    section: 'merge-requests',
    synonyms: 'mr pr assigned alert push ревью',
  },
  'notifications.ownMrDiscussion': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyOwnMrDiscussion.label',
    description: 'settings.def.notifyOwnMrDiscussion.description',
    category: 'notifications',
    scope: 'client',
    section: 'merge-requests',
    synonyms: 'mr pr thread comment alert push тред',
  },
  'notifications.ownMrChangesRequested': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyOwnMrChangesRequested.label',
    description: 'settings.def.notifyOwnMrChangesRequested.description',
    category: 'notifications',
    scope: 'client',
    section: 'merge-requests',
    synonyms: 'mr pr changes alert push доработка',
  },
  'notifications.channelUnread': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyChannelUnread.label',
    description: 'settings.def.notifyChannelUnread.description',
    category: 'notifications',
    scope: 'client',
    section: 'channels',
    synonyms: 'chat message alert push канал сообщение',
  },
  'notifications.taskAssigned': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyTaskAssigned.label',
    description: 'settings.def.notifyTaskAssigned.description',
    category: 'notifications',
    scope: 'client',
    section: 'tasks',
    synonyms: 'jira issue ticket alert push задача',
  },
  'notifications.taskStatus': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyTaskStatus.label',
    description: 'settings.def.notifyTaskStatus.description',
    category: 'notifications',
    scope: 'client',
    section: 'tasks',
    synonyms: 'jira issue ticket state alert push задача статус',
  },
  'notifications.taskMention': {
    type: 'boolean',
    default: true,
    label: 'settings.def.notifyTaskMention.label',
    description: 'settings.def.notifyTaskMention.description',
    category: 'notifications',
    scope: 'client',
    section: 'tasks',
    synonyms: 'jira issue ticket comment alert push упоминание',
  },
  'terminal.font_family': {
    type: 'string',
    default: monoFont,
    label: 'settings.def.terminalFontFamily.label',
    description: 'settings.def.terminalFontFamily.description',
    category: 'terminal',
    scope: 'client',
    synonyms: 'mono monospace typeface шрифт',
  },
  'terminal.font_size': {
    type: 'number',
    default: 13,
    label: 'settings.def.terminalFontSize.label',
    description: 'settings.def.terminalFontSize.description',
    category: 'terminal',
    scope: 'client',
    synonyms: 'zoom text size шрифт размер',
    min: 8,
    max: 32,
    step: 1,
  },
  'terminal.line_height': {
    type: 'number',
    default: 1,
    label: 'settings.def.terminalLineHeight.label',
    description: 'settings.def.terminalLineHeight.description',
    category: 'terminal',
    scope: 'client',
    min: 1,
    max: 2,
    step: 0.05,
  },
  'terminal.scrollback': {
    type: 'number',
    default: 3000,
    label: 'settings.def.terminalScrollback.label',
    description: 'settings.def.terminalScrollback.description',
    category: 'terminal',
    scope: 'client',
    synonyms: 'buffer history lines история буфер',
    min: 0,
    max: 100000,
    step: 1000,
  },
  'terminal.evictHiddenAfter': {
    type: 'number',
    default: 10,
    label: 'settings.def.terminalEvictHiddenAfter.label',
    description: 'settings.def.terminalEvictHiddenAfter.description',
    category: 'terminal',
    scope: 'client',
    synonyms: 'memory release free idle память',
    min: 0,
    max: 1440,
    step: 1,
  },
  'terminal.cursor_blink': {
    type: 'boolean',
    default: true,
    label: 'settings.def.terminalCursorBlink.label',
    description: 'settings.def.terminalCursorBlink.description',
    category: 'terminal',
    scope: 'client',
  },
  'terminal.option_as_meta': {
    type: 'boolean',
    default: isMac,
    label: 'settings.def.terminalOptionAsMeta.label',
    description: 'settings.def.terminalOptionAsMeta.description',
    category: 'terminal',
    scope: 'client',
    synonyms: 'alt macos meta keyboard клавиша',
  },
  'sessions.default_profile': {
    type: 'string',
    default: '',
    label: 'settings.providers.defaultProfile',
    description: 'settings.providers.defaultProfileDescription',
    category: 'internal',
    scope: 'agentKind',
  },
  'sessions.profile_defaults': {
    type: 'profile-defaults',
    default: {},
    label: 'settings.providers.profileDefaults',
    description: 'settings.providers.profileDefaultsDescription',
    category: 'internal',
    scope: 'agentKind',
  },
  'sessions.default_kind': {
    type: 'enum',
    default: 'claude',
    label: 'settings.def.sessionsDefaultKind.label',
    description: 'settings.def.sessionsDefaultKind.description',
    category: 'internal',
    scope: 'agentKind',
    options: DEFAULT_AGENT_KIND_OPTIONS,
  },
  'sessions.default_model': {
    type: 'string',
    default: '',
    label: 'settings.def.sessionsDefaultModel.label',
    description: 'settings.def.sessionsDefaultModel.description',
    category: 'internal',
    scope: 'agentKind',
    placeholder: 'settings.def.sessionsDefaultModel.placeholder',
  },
  'sessions.default_effort': {
    type: 'string',
    default: '',
    label: 'settings.def.sessionsDefaultEffort.label',
    description: 'settings.def.sessionsDefaultEffort.description',
    category: 'internal',
    scope: 'agentKind',
    placeholder: 'settings.def.sessionsDefaultEffort.placeholder',
  },
  'sessions.agent_kind_defaults': {
    type: 'agent-kind-defaults',
    default: {},
    label: 'settings.providers.kindDefaults',
    description: 'settings.providers.kindDefaultsDescription',
    category: 'internal',
    scope: 'agentKind',
  },
  'sessions.focusMode': {
    type: 'boolean',
    default: true,
    label: 'settings.def.sessionsFocusMode.label',
    description: 'settings.def.sessionsFocusMode.description',
    category: 'sessions',
    scope: 'client',
    section: 'chat',
    synonyms: 'thinking hide compact focus фокус рассуждения',
  },
  'sessions.first_view': {
    type: 'enum',
    default: 'chat',
    label: 'settings.def.sessionsFirstView.label',
    description: 'settings.def.sessionsFirstView.description',
    category: 'sessions',
    scope: 'client',
    section: 'chat',
    synonyms: 'default open tab channel chat первый экран',
    options: [
      { value: 'chat', label: 'settings.def.sessionsFirstView.chat' },
      { value: 'channel', label: 'settings.def.sessionsFirstView.channel' },
    ],
  },
  'sessions.mrPrompt': {
    type: 'string',
    default: '',
    label: 'settings.def.sessionsMrPrompt.label',
    description: 'settings.def.sessionsMrPrompt.description',
    category: 'sessions',
    scope: 'client',
    section: 'merge-requests',
    synonyms: 'pr merge request template prompt промпт шаблон',
    placeholder: 'forge.openSession.prompt',
  },
  'sessions.mrEndedSession': {
    type: 'enum',
    default: 'ask',
    label: 'settings.def.sessionsMrEndedSession.label',
    description: 'settings.def.sessionsMrEndedSession.description',
    category: 'sessions',
    scope: 'client',
    section: 'merge-requests',
    synonyms: 'pr merge request reopen continue завершённая',
    options: [
      { value: 'ask', label: 'settings.def.sessionsMrEndedSession.ask' },
      { value: 'continue', label: 'settings.def.sessionsMrEndedSession.continue' },
      { value: 'new', label: 'settings.def.sessionsMrEndedSession.new' },
    ],
  },
  'sessions.worktreeBase': {
    type: 'map',
    default: DAEMON_DEFAULTS.worktree_base,
    label: 'settings.def.sessionsWorktreeBase.label',
    description: 'settings.def.sessionsWorktreeBase.description',
    category: 'sessions',
    scope: 'daemon',
    section: 'worktrees',
    synonyms: 'git branch base main develop master ветка',
    placeholder: 'settings.def.sessionsWorktreeBase.placeholder',
  },
  'sessions.archiveOnMerge': {
    type: 'boolean',
    default: false,
    label: 'settings.def.sessionsArchiveOnMerge.label',
    description: 'settings.def.sessionsArchiveOnMerge.description',
    category: 'sessions',
    scope: 'client',
    section: 'merge-requests',
    synonyms: 'pr mr close end merge завершать',
  },
  'sessions.archiveOnClose': {
    type: 'boolean',
    default: true,
    label: 'settings.def.sessionsArchiveOnClose.label',
    description: 'settings.def.sessionsArchiveOnClose.description',
    category: 'sessions',
    scope: 'client',
    section: 'lifecycle',
    synonyms: 'tab close end archive вкладка закрыть',
  },
  'sessions.externalDays': {
    type: 'number',
    default: 14,
    label: 'settings.def.sessionsExternalDays.label',
    description: 'settings.def.sessionsExternalDays.description',
    category: 'sessions',
    scope: 'client',
    section: 'lifecycle',
    synonyms: 'ide cli outside external внешние',
    min: 0,
    max: 365,
    step: 1,
  },
  'cleanup.staleDays': {
    type: 'number',
    default: 30,
    label: 'cleanup.setting.label',
    description: 'cleanup.setting.description',
    category: 'sessions',
    scope: 'client',
    section: 'worktrees',
    synonyms: 'prune delete old cleanup очистка устаревшие',
    min: 1,
    max: 365,
    step: 1,
  },
  'sessions.restoreOnRestart': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.restore_sessions,
    label: 'settings.def.sessionsRestoreOnRestart.label',
    description: 'settings.def.sessionsRestoreOnRestart.description',
    category: 'sessions',
    scope: 'daemon',
    section: 'lifecycle',
    synonyms: 'reopen resume reboot restart восстановить перезапуск',
  },
  'daemon.gitInitOnCreate': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.git_init_on_create,
    label: 'settings.def.daemonGitInitOnCreate.label',
    description: 'settings.def.daemonGitInitOnCreate.description',
    category: 'sessions',
    scope: 'daemon',
    section: 'worktrees',
    synonyms: 'repository folder init git репозиторий',
  },
  'daemon.prewarm': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.prewarm,
    label: 'settings.def.daemonPrewarm.label',
    description: 'settings.def.daemonPrewarm.description',
    category: 'sessions',
    scope: 'daemon',
    section: 'lifecycle',
    synonyms: 'preload warm fast memory предзапуск прогрев',
  },
  'daemon.claudeLimits': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.claude_limits,
    label: 'settings.def.daemonClaudeLimits.label',
    description: 'settings.def.daemonClaudeLimits.description',
    category: 'providers',
    scope: 'daemon',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'quota usage subscription anthropic лимиты подписка',
  },
  'daemon.grokLimits': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.grok_limits,
    label: 'settings.def.daemonGrokLimits.label',
    description: 'settings.def.daemonGrokLimits.description',
    category: 'providers',
    scope: 'daemon',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'quota usage subscription xai лимиты подписка',
  },
  'daemon.checkpointsClaude': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.checkpoints_claude,
    label: 'settings.def.daemonCheckpointsClaude.label',
    description: 'settings.def.daemonCheckpointsClaude.description',
    category: 'providers',
    scope: 'daemon',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'rewind snapshot undo контрольные точки',
  },
  'daemon.turnSummary': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.turn_summary,
    label: 'settings.def.daemonTurnSummary.label',
    description: 'settings.def.daemonTurnSummary.description',
    category: 'chat',
    scope: 'daemon',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'channel post digest summary сводка канал',
  },
  'daemon.channels': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.channels,
    label: 'settings.def.daemonChannels.label',
    description: 'settings.def.daemonChannels.description',
    category: 'chat',
    scope: 'daemon',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'channel messaging posts каналы',
  },
  'daemon.continueAfterLimit': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.continue_after_limit,
    label: 'settings.def.daemonContinueAfterLimit.label',
    description: 'settings.def.daemonContinueAfterLimit.description',
    category: 'router',
    scope: 'daemon',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'resume retry quota reset лимит продолжить',
  },
  'daemon.suggestedPrompts': {
    type: 'boolean',
    default: DAEMON_DEFAULTS.suggested_prompts,
    label: 'settings.def.daemonSuggestedPrompts.label',
    description: 'settings.def.daemonSuggestedPrompts.description',
    category: 'sessions',
    scope: 'daemon',
    section: 'chat',
    synonyms: 'autocomplete next guess tab подсказка промпт',
  },
  'sessions.unloadIdleAfter': {
    type: 'enum',
    default: DAEMON_DEFAULTS.session_idle_timeout,
    label: 'settings.def.sessionsUnloadIdleAfter.label',
    description: 'settings.def.sessionsUnloadIdleAfter.description',
    category: 'sessions',
    scope: 'daemon',
    section: 'lifecycle',
    synonyms: 'memory sleep timeout idle выгрузка память',
    options: [
      { value: 'off', label: 'settings.def.sessionsUnloadIdleAfter.off' },
      { value: '1m', label: 'settings.def.sessionsUnloadIdleAfter.m1' },
      { value: '5m', label: 'settings.def.sessionsUnloadIdleAfter.m5' },
      { value: '15m', label: 'settings.def.sessionsUnloadIdleAfter.m15' },
      { value: '30m', label: 'settings.def.sessionsUnloadIdleAfter.m30' },
      { value: '1h', label: 'settings.def.sessionsUnloadIdleAfter.h1' },
    ],
  },
  'sessions.archiveEndedAfter': {
    type: 'enum',
    default: DAEMON_DEFAULTS.session_archive_after,
    label: 'settings.def.sessionsArchiveEndedAfter.label',
    description: 'settings.def.sessionsArchiveEndedAfter.description',
    category: 'sessions',
    scope: 'daemon',
    section: 'lifecycle',
    synonyms: 'cleanup auto archive timeout архив',
    options: [
      { value: 'off', label: 'settings.def.sessionsArchiveEndedAfter.off' },
      { value: '1d', label: 'settings.def.sessionsArchiveEndedAfter.d1' },
      { value: '3d', label: 'settings.def.sessionsArchiveEndedAfter.d3' },
      { value: '7d', label: 'settings.def.sessionsArchiveEndedAfter.d7' },
      { value: '14d', label: 'settings.def.sessionsArchiveEndedAfter.d14' },
      { value: '30d', label: 'settings.def.sessionsArchiveEndedAfter.d30' },
    ],
  },
  'workbench.hot': {
    type: 'enum',
    default: 'titlebar',
    label: 'hot.setting.label',
    description: 'hot.setting.description',
    category: 'appearance',
    scope: 'client',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'alt ctrl+tab switcher titlebar hot переключение сессии',
    options: [
      { value: 'titlebar', label: 'hot.mode.titlebar' },
      { value: 'off', label: 'hot.mode.off' },
    ],
  },
  'voice.model': {
    type: 'string',
    default: 'handy-computer/parakeet-ultra-gguf',
    label: 'voice.settings.model.label',
    description: 'voice.settings.model.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.language': {
    type: 'string',
    default: 'auto',
    label: 'voice.settings.language.label',
    description: 'voice.settings.language.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.microphone': {
    type: 'string',
    default: '',
    label: 'voice.settings.microphone.label',
    description: 'voice.settings.microphone.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.wakePhrase': {
    type: 'string',
    default: 'hey berth',
    label: 'voice.setting.label',
    description: 'voice.setting.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.filterSilence': {
    type: 'boolean',
    default: true,
    label: 'voice.settings.filterSilence.label',
    description: 'voice.settings.filterSilence.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.removeFillers': {
    type: 'boolean',
    default: false,
    label: 'voice.settings.removeFillers.label',
    description: 'voice.settings.removeFillers.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.streaming': {
    type: 'boolean',
    default: true,
    label: 'voice.settings.streaming.label',
    description: 'voice.settings.streaming.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.acceleration': {
    type: 'string',
    default: 'auto',
    label: 'voice.settings.acceleration.label',
    description: 'voice.settings.acceleration.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.unloadAfter': {
    type: 'enum',
    default: '10m',
    label: 'voice.settings.unloadAfter.label',
    description: 'voice.settings.unloadAfter.description',
    category: 'voice',
    scope: 'client',
    options: [
      { value: 'never', label: 'voice.settings.unloadAfter.never' },
      { value: 'immediately', label: 'voice.settings.unloadAfter.immediately' },
      { value: '2m', label: 'voice.settings.unloadAfter.2m' },
      { value: '5m', label: 'voice.settings.unloadAfter.5m' },
      { value: '10m', label: 'voice.settings.unloadAfter.10m' },
      { value: '15m', label: 'voice.settings.unloadAfter.15m' },
      { value: '1h', label: 'voice.settings.unloadAfter.1h' },
    ],
  },
  'voice.dictionary': {
    type: 'map',
    default: {},
    label: 'voice.settings.dictionary.label',
    description: 'voice.settings.dictionary.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.cleanup.enabled': {
    type: 'boolean',
    default: false,
    label: 'voice.cleanup.enabled.label',
    description: 'voice.cleanup.enabled.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.cleanup.provider': {
    type: 'enum',
    default: 'anthropic_api',
    label: 'voice.cleanup.provider.label',
    description: 'voice.cleanup.provider.description',
    category: 'voice',
    scope: 'client',
    options: [
      { value: 'anthropic_api', label: 'voice.cleanup.provider.anthropic' },
      { value: 'openai_api', label: 'voice.cleanup.provider.openai' },
      { value: 'openrouter', label: 'voice.cleanup.provider.openrouter' },
      { value: 'grok', label: 'voice.cleanup.provider.grok' },
      { value: 'custom', label: 'voice.cleanup.provider.custom' },
    ],
  },
  'voice.cleanup.model': {
    type: 'string',
    default: '',
    label: 'voice.cleanup.model.label',
    description: 'voice.cleanup.model.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.cleanup.customUrl': {
    type: 'string',
    default: '',
    label: 'voice.cleanup.customUrl.label',
    description: 'voice.cleanup.customUrl.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.cleanup.sendDraftContext': {
    type: 'boolean',
    default: false,
    label: 'voice.cleanup.sendDraftContext.label',
    description: 'voice.cleanup.sendDraftContext.description',
    category: 'voice',
    scope: 'client',
  },
  'voice.cleanup.prompt': {
    type: 'string',
    default: '',
    label: 'voice.cleanup.prompt.label',
    description: 'voice.cleanup.prompt.description',
    category: 'voice',
    scope: 'client',
  },
  'files.autoSave': {
    type: 'enum',
    default: 'off',
    label: 'files.settings.autoSave.label',
    description: 'files.settings.autoSave.description',
    category: 'app',
    scope: 'client',
    legacyCategory: 'settings.legacyCategory.files',
    synonyms: 'save editor blur delay автосохранение сохранение файлы',
    options: [
      { value: 'off', label: 'files.settings.autoSave.off' },
      { value: 'onBlur', label: 'files.settings.autoSave.onBlur' },
      { value: 'afterDelay', label: 'files.settings.autoSave.afterDelay' },
    ],
  },
  'tree.jiraProjects': {
    type: 'map',
    default: {},
    label: 'settings.def.treeJiraProjects.label',
    description: 'settings.def.treeJiraProjects.description',
    category: 'internal',
    scope: 'workspace',
    placeholder: 'settings.def.treeJiraProjects.placeholder',
  },
  'connectors.trackerWriteBack': {
    type: 'boolean',
    default: false,
    label: 'settings.def.trackerWriteBack.label',
    description: 'settings.def.trackerWriteBack.description',
    category: 'connectors',
    scope: 'client',
    legacyCategory: 'settings.category.sessions',
    synonyms: 'jira gitlab comment issue tracker комментарий трекер',
  },
  'connectors.autoReconnect': {
    type: 'boolean',
    default: true,
    label: 'settings.def.connectorsAutoReconnect.label',
    description: 'settings.def.connectorsAutoReconnect.description',
    category: 'internal',
    scope: 'client',
  },
  'remote.enabled': {
    type: 'boolean',
    default: false,
    label: 'remote.def.enabled.label',
    description: 'remote.def.enabled.description',
    category: 'remote',
    scope: 'client',
    synonyms: 'phone mobile server pair access удалённый телефон',
  },
  'remote.bind': {
    type: 'enum',
    default: 'localhost',
    label: 'remote.def.bind.label',
    description: 'remote.def.bind.description',
    category: 'remote',
    scope: 'client',
    synonyms: 'listen interface ip tailscale lan localhost адрес',
    options: [
      { value: 'localhost', label: 'remote.def.bind.localhost' },
      { value: 'lan', label: 'remote.def.bind.lan' },
      { value: 'tailscale', label: 'remote.def.bind.tailscale' },
      { value: 'tailscale-https', label: 'remote.def.bind.tailscaleHttps' },
    ],
  },
  'app.sourceRepo': {
    type: 'string',
    default: '',
    label: 'update.setting.label',
    description: 'update.setting.description',
    category: 'app',
    scope: 'client',
    synonyms: 'git checkout build update repo исходники обновление',
    placeholder: 'update.setting.placeholder',
  },
  'app.autoUpdate': {
    type: 'boolean',
    default: true,
    label: 'update.autoSetting.label',
    description: 'update.autoSetting.description',
    category: 'app',
    scope: 'client',
    synonyms: 'upgrade release check auto update обновление',
  },
  'diagnostics.send': {
    type: 'boolean',
    default: false,
    label: 'diagnostics.sendSetting.label',
    description: 'diagnostics.sendSetting.description',
    category: 'internal',
    scope: 'client',
  },
  'remote.ssh': {
    type: 'string',
    default: '',
    label: 'remote.def.ssh.label',
    description: 'remote.def.ssh.description',
    category: 'remote',
    scope: 'client',
    restart: true,
    synonyms: 'ssh machine host daemon remote удалённая машина',
    placeholder: 'remote.def.ssh.placeholder',
  },
  'remote.port': {
    type: 'number',
    default: 4477,
    label: 'remote.def.port.label',
    description: 'remote.def.port.description',
    category: 'remote',
    scope: 'client',
    synonyms: 'tcp number server порт',
    min: 1024,
    max: 65535,
    step: 1,
  },
} as const satisfies Record<string, SettingDef>;

export type SettingKey = keyof typeof SETTINGS;

const SESSIONS_SECTIONS = [
  { id: 'chat', label: 'settings.sections.sessions.chat' },
  { id: 'worktrees', label: 'settings.sections.sessions.worktrees' },
  { id: 'merge-requests', label: 'settings.sections.sessions.mergeRequests' },
  { id: 'lifecycle', label: 'settings.sections.sessions.lifecycle' },
] as const satisfies readonly { readonly id: SettingSectionId; readonly label: PlainKey }[];

const NOTIFICATION_SECTIONS = [
  { id: 'agents', label: 'settings.sections.notifications.agents' },
  { id: 'channels', label: 'settings.sections.notifications.channels' },
  { id: 'merge-requests', label: 'settings.sections.notifications.mergeRequests' },
  { id: 'tasks', label: 'settings.sections.notifications.tasks' },
] as const satisfies readonly { readonly id: SettingSectionId; readonly label: PlainKey }[];

export function sectionMetaFor(categoryId: Category): readonly { readonly id: SettingSectionId; readonly label: PlainKey }[] {
  if (categoryId === 'sessions') return SESSIONS_SECTIONS;
  if (categoryId === 'notifications') return NOTIFICATION_SECTIONS;
  return [];
}
export function isDefaultAgentKind(value: string): value is DefaultAgentKind {
  return DEFAULT_AGENT_KIND_OPTIONS.some((option) => option.value === value);
}

type ValueOf<D> = D extends { type: 'boolean' }
  ? boolean
  : D extends { type: 'number' }
    ? number
    : D extends { type: 'enum'; options: readonly { value: infer V }[] }
      ? V
      : D extends { type: 'map' }
        ? Readonly<Record<string, string>>
        : D extends AgentKindDefaultsDef
          ? AgentKindDefaults
          : D extends ProfileDefaultsDef
            ? ProfileDefaults
            : string;
export type SettingValues = { [K in SettingKey]: ValueOf<(typeof SETTINGS)[K]> };

export const SETTING_KEYS = Object.keys(SETTINGS) as SettingKey[];

export function isSettingKey(key: string): key is SettingKey {
  return Object.hasOwn(SETTINGS, key);
}

export function defaultValues(): SettingValues {
  return Object.fromEntries(SETTING_KEYS.map((key) => [key, SETTINGS[key].default])) as SettingValues;
}

export function checkValue(def: SettingDef, raw: unknown): string | null {
  switch (def.type) {
    case 'boolean':
      return typeof raw === 'boolean' ? null : tr('settings.problem.expectedBoolean');
    case 'number':
      if (typeof raw !== 'number' || !Number.isFinite(raw)) return tr('settings.problem.expectedNumber');
      return raw < def.min || raw > def.max ? tr('settings.problem.range', { min: def.min, max: def.max }) : null;
    case 'string':
      return typeof raw === 'string' ? null : tr('settings.problem.expectedString');
    case 'enum':
      return typeof raw === 'string' && def.options.some((option) => option.value === raw) ? null : tr('settings.problem.oneOf', { values: def.options.map((option) => option.value).join(', ') });
    case 'map':
      return typeof raw === 'object' && raw !== null && !Array.isArray(raw) && Object.values(raw).every((value) => typeof value === 'string') ? null : tr('settings.problem.expectedMap');
    case 'agent-kind-defaults':
      return isRecord(raw) && Object.entries(raw).every(([kind, defaults]) => isDefaultAgentKind(kind) && isLaunchDefaults(defaults)) ? null : tr('settings.providers.kindDefaultsDescription');
    case 'profile-defaults':
      return isRecord(raw) && Object.entries(raw).every(([id, defaults]) => !!id.trim() && isLaunchDefaults(defaults)) ? null : tr('settings.providers.profileDefaultsDescription');
  }
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function isLaunchDefaults(value: unknown): boolean {
  return isRecord(value) && Object.entries(value).every(([key, entry]) => (key === 'model' || key === 'effort') && typeof entry === 'string');
}

export function coerceValue(def: SettingDef, raw: unknown): SettingValues[SettingKey] | undefined {
  if (def.type === 'number' && typeof raw === 'number' && Number.isFinite(raw)) {
    const clamped = Math.min(def.max, Math.max(def.min, raw));
    return Number.isInteger(def.step) ? Math.round(clamped) : Math.round(clamped * 1000) / 1000;
  }
  return checkValue(def, raw) === null ? (raw as SettingValues[SettingKey]) : undefined;
}
