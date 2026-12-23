import { sessionViewModes, showViewInActivePanel } from '../features/session-view-switch';
import { zoomTerminal } from '../widgets/terminal';
import { toggleChatDictation, toggleChatFocusMode, toggleChatVoice, toggleChatVoiceMute, zoomChat } from '../widgets/conversation';
import { isDesktop } from '../bridge';
import { openCleanup } from '../features/cleanup';
import { reopenFirstRun } from '../shared/model/firstRun';
import { navigate, openSettings, view } from '../shared/model/nav';
import { toggleTheme } from '../shared/ui/appearance';
import { requestSidebarSearch, sidebarCollapsed, sidebarLocalPage, toggleSidebar, type SidebarLocalPage } from '../shared/model/sidebar';
import { treeTab } from '../features/work-tree';
import { useSessionDock } from '../entities/session';
import { toggleInspector } from '../shared/model/inspector';
import { openUpdate } from '../features/update';
import { resetDockLayout, toggleMaximizedGroup, toggleQuickOpen } from '../shared/model/dock';
import { openLayoutExternal } from '../shared/model/layoutFile';
import { movePanel, splitPanel } from '../shared/model/dockMoves';
import { creatingIn, startNewSession } from '../features/new-session';
import { openNextNeedingYou } from '../features/attention';
import { openSearch } from '../widgets/search';
import { openGettingStarted } from '../widgets/getting-started';
import { toggleWakeWord } from '../features/voice-input';
import { openRules } from '../entities/rule';
import { openWork } from '../entities/work';
import { openFactory } from '../entities/factory';
import { openApps } from '../entities/app';
import { paletteOpen } from '../shared/lib/commands/context';
import { openKeymapExternal } from '../shared/lib/commands/keymap';
import { defineAction } from '../shared/lib/commands/registry';

const NAVIGATION = 'commands.category.navigation';
const VIEW = 'commands.category.view';
const TERMINAL = 'commands.category.terminal';
const KEYS = 'commands.category.keys';
const APP = 'commands.category.app';

defineAction({ id: 'palette.open', title: 'commands.action.paletteOpen', category: VIEW, run: () => (paletteOpen.value = !paletteOpen.value) });

const openSidebarPage = (target: SidebarLocalPage | 'mrs' | 'reviews' | 'tasks') => {
  if (target === 'mrs' || target === 'reviews' || target === 'tasks') {
    sidebarLocalPage.value = 'all';
    treeTab.value = target;
  } else {
    sidebarLocalPage.value = target;
    treeTab.value = 'sessions';
  }
  sidebarCollapsed.value = false;
  if (view.value.kind !== 'agents') void navigate({ kind: 'agents' });
};

defineAction({ id: 'nav.agents', title: 'commands.action.navAgents', category: NAVIGATION, run: () => navigate({ kind: 'agents' }) });
defineAction({ id: 'nav.inbox', title: 'commands.action.navInbox', category: NAVIGATION, run: () => openSidebarPage('inbox') });
defineAction({ id: 'nav.sessions', title: 'commands.action.navSessions', category: NAVIGATION, run: () => openSidebarPage('all') });
defineAction({ id: 'nav.channels', title: 'commands.action.navChannels', category: NAVIGATION, run: () => openSidebarPage('channels') });
defineAction({ id: 'nav.mrs', title: 'commands.action.navMrs', category: NAVIGATION, run: () => openSidebarPage('mrs') });
defineAction({ id: 'nav.reviews', title: 'commands.action.navReviews', category: NAVIGATION, run: () => openSidebarPage('reviews') });
defineAction({ id: 'nav.tasks', title: 'commands.action.navTasks', category: NAVIGATION, run: () => openSidebarPage('tasks') });
defineAction({ id: 'nav.metrics', title: 'commands.action.navMetrics', category: NAVIGATION, run: () => {
  if (view.value.kind !== 'agents') void navigate({ kind: 'agents' }).then(() => useSessionDock().openMetrics());
  else useSessionDock().openMetrics();
} });
defineAction({ id: 'nav.jira', title: 'commands.action.navJira', category: NAVIGATION, run: () => navigate({ kind: 'jira' }) });
defineAction({ id: 'nav.rules', title: 'rules.action.open', category: NAVIGATION, run: openRules });
defineAction({ id: 'nav.work', title: 'work.action.open', category: NAVIGATION, run: openWork });
defineAction({ id: 'nav.factory', title: 'factory.action.open', category: NAVIGATION, run: openFactory });
defineAction({ id: 'nav.apps', title: 'apps.action.open', category: NAVIGATION, run: openApps });
defineAction({ id: 'nav.confluence', title: 'commands.action.navConfluence', category: NAVIGATION, run: () => navigate({ kind: 'confluence' }) });
defineAction({ id: 'nav.settings', title: 'commands.action.navSettings', category: VIEW, run: () => openSettings() });

defineAction({ id: 'sidebar.toggle', title: 'commands.action.sidebarToggle', category: VIEW, run: toggleSidebar });
defineAction({ id: 'inspector.toggle', title: 'inspector.action.toggle', category: VIEW, run: toggleInspector });
defineAction({ id: 'sidebar.search', title: 'commands.action.sidebarSearch', category: NAVIGATION, run: requestSidebarSearch });
defineAction({ id: 'theme.toggle', title: 'commands.action.themeToggle', category: VIEW, run: toggleTheme });

defineAction({ id: 'terminal.zoomIn', title: 'commands.action.terminalZoomIn', category: TERMINAL, run: () => zoomTerminal(1) });
defineAction({ id: 'terminal.zoomOut', title: 'commands.action.terminalZoomOut', category: TERMINAL, run: () => zoomTerminal(-1) });
defineAction({ id: 'terminal.zoomReset', title: 'commands.action.terminalZoomReset', category: TERMINAL, run: () => zoomTerminal(0) });
defineAction({ id: 'chat.zoomIn', title: 'commands.action.chatZoomIn', category: VIEW, run: () => zoomChat(1) });
defineAction({ id: 'chat.zoomOut', title: 'commands.action.chatZoomOut', category: VIEW, run: () => zoomChat(-1) });
defineAction({ id: 'chat.zoomReset', title: 'commands.action.chatZoomReset', category: VIEW, run: () => zoomChat(0) });
defineAction({ id: 'chat.toggleFocus', title: 'commands.action.chatToggleFocus', category: VIEW, run: toggleChatFocusMode });

defineAction({ id: 'agents.quickOpen', title: 'commands.action.agentsQuickOpen', category: NAVIGATION, run: toggleQuickOpen });
defineAction({ id: 'search.open', title: 'commands.action.searchOpen', category: NAVIGATION, run: () => openSearch() });
defineAction({ id: 'inbox.nextWaiting', title: 'commands.action.inboxNextWaiting', category: NAVIGATION, run: openNextNeedingYou });
defineAction({ id: 'agents.newSession', title: 'commands.action.agentsNewSession', category: NAVIGATION, run: startNewSession });
for (const mode of sessionViewModes) {
  defineAction({ id: mode.action, title: mode.commandLabel, category: VIEW, when: mode.view === 'terminal' ? '!phone' : undefined, run: () => showViewInActivePanel(mode.view) });
}
defineAction({ id: 'dock.toggleMaximize', title: 'commands.action.dockToggleMaximize', category: VIEW, run: toggleMaximizedGroup });
defineAction({ id: 'dock.resetLayout', title: 'commands.action.dockResetLayout', category: VIEW, run: resetDockLayout });
defineAction({ id: 'layout.openFile', title: 'commands.action.layoutOpenFile', category: VIEW, run: () => openLayoutExternal() });
defineAction({ id: 'dock.splitRight', title: 'commands.action.dockSplitRight', category: VIEW, run: () => splitPanel('right') });
defineAction({ id: 'dock.splitDown', title: 'commands.action.dockSplitDown', category: VIEW, run: () => splitPanel('down') });
defineAction({ id: 'dock.moveLeft', title: 'commands.action.dockMoveLeft', category: VIEW, run: () => movePanel('left') });
defineAction({ id: 'dock.moveRight', title: 'commands.action.dockMoveRight', category: VIEW, run: () => movePanel('right') });
defineAction({ id: 'dock.moveUp', title: 'commands.action.dockMoveUp', category: VIEW, run: () => movePanel('up') });
defineAction({ id: 'dock.moveDown', title: 'commands.action.dockMoveDown', category: VIEW, run: () => movePanel('down') });

defineAction({ id: 'voice.pushToTalk', title: 'voice.action.pushToTalk', category: 'voice.category', run: () => { if (!creatingIn.value) toggleChatDictation(); }, when: 'view == agents' });
defineAction({ id: 'voice.chatMode', title: 'voice.action.chatMode', category: 'voice.category', run: () => { if (!creatingIn.value) toggleChatVoice(); }, when: 'view == agents' });
defineAction({ id: 'voice.mute', title: 'voice.action.mute', category: 'voice.category', run: () => { if (!creatingIn.value) toggleChatVoiceMute(); }, when: 'view == agents' });
defineAction({ id: 'voice.wakeWord', title: 'voice.action.wakeWord', category: 'voice.category', run: toggleWakeWord });

defineAction({ id: 'keymap.openSettings', title: 'commands.action.keymapOpenSettings', category: KEYS, run: () => openSettings('keymap') });
defineAction({ id: 'app.gettingStarted', title: 'commands.action.gettingStarted', category: APP, run: openGettingStarted });
if (isDesktop) {
  defineAction({ id: 'app.welcome', title: 'commands.action.appWelcome', category: APP, run: reopenFirstRun });
  defineAction({ id: 'app.update', title: 'update.action.update', category: APP, run: () => openUpdate('update'), when: 'selfUpdate || releaseUpdate' });
  defineAction({ id: 'app.rollback', title: 'update.action.rollback', category: APP, run: () => openUpdate('rollback'), when: 'selfUpdate' });
  defineAction({ id: 'worktrees.cleanup', title: 'cleanup.action', category: APP, run: openCleanup });
}

defineAction({ id: 'keymap.openFile', title: 'commands.action.keymapOpenFile', category: KEYS, run: () => openKeymapExternal() });
