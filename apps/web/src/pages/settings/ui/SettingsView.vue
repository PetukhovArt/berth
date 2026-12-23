<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, shallowRef, useTemplateRef, watch, type Component } from 'vue';
import { ArrowLeft, Bell, Bot, ChevronRight, ExternalLink, Factory, FileJson, Keyboard, MessageSquare, Mic, Palette, Plug, RefreshCw, Search, SessionsIcon, SlidersHorizontal, Smartphone, SquareTerminal, Users, Waypoints, X } from '../../../shared/ui/icons';
import { VButton, VDialog, VInputText, VListbox, VMessage, VRowButton, VTag, isMotionEnabled, useIsPhone, vTooltip, VIconButton } from '../../../shared/ui/kit';
import { ConnectorsPanel } from '../../../features/manage-connectors';
import { RouterPanel } from '../../../features/edit-router';
import { FactorySettings } from '../../../widgets/factory-panel';
import { ChatBridgePanel } from '../../../features/chat-bridge';
import { HubAdminPanel } from '../../../features/hub-admin';
import { MachinesPanel } from '../../../features/machines';
import { ModelAccessPanel, ModelRatesRow } from '../../../features/model-access';
import BackBar from '../../../shared/ui/BackBar.vue';
import SettingField from '../../../shared/ui/SettingField.vue';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { withViewTransition } from '../../../shared/ui/motion/motion';
import { leaveSettings, requestedSettingsCategory, requestedSettingsSection, viewBeforeSettings } from '../../../shared/model/nav';
import { dismissFirstRun, reopenFirstRun } from '../../../shared/model/firstRun';
import { selectSettingsPreview, settingsPreview } from '../../../shared/model/settingsPreview';
import { useDock } from '../../../shared/model/dock';
import { openRules } from '../../../entities/rule';
import { listActions } from '../../../shared/lib/commands/registry';
import { shortcutsOf } from '../../../shared/lib/commands/keymap';
import { fuzzyScore } from '../../../shared/lib/fuzzy';
import SettingRow from './SettingRow.vue';
import SectionToggle from '../../../shared/ui/SectionToggle.vue';
import ThemePaletteRow from './ThemePaletteRow.vue';
import { KeymapPanel } from '../../../features/keymap-editor';
import { RemotePanel, SshMachineRow } from '../../../features/remote-access';
import { ProvidersPanel } from '../../../features/manage-providers';
import { PushToggle } from '../../../features/web-push';
import { VoiceSettingsPanel } from '../../../features/voice-input';
import { UpdatesPanel } from '../../../features/update';
import { DockLayoutRow } from '../../../features/dock-layout';
import { hasBackend, isDesktop } from '../../../bridge';
import SettingsJsonEditor from '../../../shared/ui/SettingsJsonEditor.vue';
import { CATEGORIES, CATEGORY_GROUPS, SETTINGS, SETTING_KEYS, sectionMetaFor, type SettingKey } from '../../../shared/config/settings/schema';
import { useSettings } from '../../../shared/config/settings/store';
import { describeFailure } from '../../../shared/lib/config-file/parse';
import { hostPlatform } from '../../../shared/lib/platform';

const DESKTOP_ONLY_CATEGORIES = new Set<string>(['terminal', 'keymap']);
const DESKTOP_ONLY_KEYS = new Set<SettingKey>(['app.sourceRepo', 'app.autoUpdate', 'app.launchAtLogin', 'window.closeToTray', 'remote.enabled', 'remote.bind', 'remote.port', 'remote.ssh']);
const LOCAL_VOICE_KEYS = new Set<SettingKey>(['voice.model', 'voice.language', 'voice.microphone', 'voice.wakePhrase', 'voice.filterSilence', 'voice.removeFillers', 'voice.streaming', 'voice.acceleration', 'voice.unloadAfter', 'voice.dictionary']);

const { t } = useI18n();
const { values, parseError, issues, ioError, text, saveText, openExternal, canOpenExternal } = useSettings();

const query = shallowRef('');
type CategoryId = (typeof CATEGORIES)[number]['id'];
const category = shallowRef<CategoryId>('appearance');
const rawMode = shallowRef(false);
const picked = shallowRef(false);
const contentEl = useTemplateRef<HTMLElement>('contentEl');

const CATEGORY_ICONS: Record<CategoryId, Component> = { factory: Factory, appearance: Palette, terminal: SquareTerminal, sessions: SessionsIcon, voice: Mic, providers: Bot, router: Waypoints, connectors: Plug, chat: MessageSquare, team: Users, remote: Smartphone, app: RefreshCw, keymap: Keyboard, notifications: Bell };

const phone = useIsPhone();
const desktopClient = computed(() => isDesktop && !phone.value);
const preview = computed(() => (phone.value ? null : settingsPreview.value));
const dialogPreview = computed(() => preview.value === 'dialog');
const visibleCategories = computed(() => CATEGORIES.filter((entry) => desktopClient.value || !DESKTOP_ONLY_CATEGORIES.has(entry.id)));
const categoryGroups = computed(() =>
  CATEGORY_GROUPS.map((group) => ({
    id: group.id,
    label: t(group.label),
    options: visibleCategories.value
      .filter((entry) => entry.group === group.id)
      .map((entry) => ({ value: entry.id, label: t(entry.label) })),
  })).filter((group) => group.options.length > 0),
);
watch(visibleCategories, (list) => {
  if (!list.some((entry) => entry.id === category.value)) category.value = 'appearance';
});

const normalizedQuery = computed(() => query.value.trim().toLowerCase());
const activeCategory = computed(() => (rawMode.value || normalizedQuery.value || (phone.value && !picked.value) ? null : category.value));
const showDetail = computed(() => picked.value || rawMode.value || Boolean(normalizedQuery.value));
const headerHidden = computed(() => showDetail.value && !normalizedQuery.value);
const detailTitle = computed(() => {
  if (rawMode.value) return 'settings.json';
  if (normalizedQuery.value) return t('settings.search');
  return t(CATEGORIES.find((entry) => entry.id === category.value)?.label ?? 'settings.title');
});
watch(normalizedQuery, (value) => {
  if (value) rawMode.value = false;
});

function matchesWords(haystack: string): boolean {
  const q = normalizedQuery.value;
  if (!q) return true;
  const lower = haystack.toLowerCase();
  return q.split(/\s+/).every((word) => lower.includes(word));
}

function valueTextOf(key: SettingKey): string {
  const def = SETTINGS[key];
  const val = values.value[key];
  if (def.type === 'boolean') return val ? 'true on enabled вкл включено' : 'false off disabled выкл выключено';
  if (def.type === 'enum') {
    const matched = def.options.find((opt) => opt.value === val);
    return `${String(val)} ${matched ? t(matched.label) : ''}`;
  }
  if (typeof val === 'object' && val !== null) {
    return Object.entries(val)
      .map(([k, v]) => `${k}=${String(v)}`)
      .join(' ');
  }
  return String(val);
}

function settingVisible(key: SettingKey): boolean {
  const def = SETTINGS[key];
  if (!desktopClient.value && (DESKTOP_ONLY_KEYS.has(key) || DESKTOP_ONLY_CATEGORIES.has(def.category))) return false;
  if (key === 'app.externalEditor' && (!desktopClient.value || hostPlatform.value.os !== 'windows')) return false;
  return true;
}

function settingMatches(key: SettingKey): boolean {
  if (!settingVisible(key)) return false;
  const def = SETTINGS[key];
  const cat = CATEGORIES.find((entry) => entry.id === def.category);
  const legacy = 'legacyCategory' in def && def.legacyCategory ? t(def.legacyCategory) : '';
  const synonyms = 'synonyms' in def && def.synonyms ? def.synonyms : '';
  const haystack = `${key} ${t(def.label)} ${t(def.description)} ${cat ? t(cat.label) : ''} ${legacy} ${synonyms} ${valueTextOf(key)}`;
  return matchesWords(haystack);
}

function panelShown(id: CategoryId, keywords: string) {
  if (!visibleCategories.value.some((entry) => entry.id === id)) return false;
  if (!normalizedQuery.value) return category.value === id;
  return matchesWords(keywords);
}

const keymapCategoryMatches = computed(() => Boolean(normalizedQuery.value) && desktopClient.value && matchesWords(`${t('settings.category.keymap')} ${t('settings.keymapKeywords')}`));
const keymapActionMatches = computed(() => {
  const text = query.value.trim();
  if (!text || !desktopClient.value) return false;
  return listActions().some((action) => {
    const shortcuts = shortcutsOf(action.id)
      .map((shortcut) => shortcut.label)
      .join(' ');
    return fuzzyScore(text, `${t(action.category)} ${t(action.title)} ${action.id} ${shortcuts}`) !== null;
  });
});
const showKeymap = computed(() => !normalizedQuery.value && desktopClient.value && category.value === 'keymap');
const showKeymapInSearch = computed(() => Boolean(normalizedQuery.value) && desktopClient.value && (keymapCategoryMatches.value || keymapActionMatches.value));

const remoteKeywords = computed(() => {
  const parts = [t('remote.category'), t('settings.remoteKeywords')];
  if (desktopClient.value) {
    for (const key of ['remote.enabled', 'remote.bind', 'remote.port', 'remote.ssh'] as const) {
      parts.push(key, t(SETTINGS[key].label), t(SETTINGS[key].description), valueTextOf(key));
    }
    for (const key of [
      'remote.panel.copy',
      'remote.panel.regenerate',
      'remote.panel.regenerateHint',
      'remote.panel.revoke',
      'remote.panel.addDevice',
      'remote.panel.devices',
      'remote.panel.clients',
      'remote.panel.pairing',
      'remote.panel.addresses',
      'remote.panel.installTailscale',
      'remote.panel.useLan',
    ] as const) {
      parts.push(t(key));
    }
  }
  return parts.join(' ');
});
const showRemote = computed(() => panelShown('remote', remoteKeywords.value));
const showRemoteEnabledAbove = computed(() => desktopClient.value && showRemote.value);

const preReviewSearch = computed(() => t('router.preReview').toLowerCase());
const showRouter = computed(() => panelShown('router', `${t('settings.category.router')} ${t('settings.routerKeywords')}`));
const showFactory = computed(() => panelShown('factory', `${t('factory.title')} factory blueprint ${preReviewSearch.value}`));
const showProviders = computed(() => panelShown('providers', `${t('settings.category.providers')} ${t('settings.providerKeywords')}`));
const showConnectors = computed(() => panelShown('connectors', `${t('settings.category.connectors')} ${t('settings.connectorKeywords')}`));
const connectorAdvancedOpen = shallowRef(false);
const showConnectorReconnect = computed(() => {
  if (!normalizedQuery.value) return category.value === 'connectors' && connectorAdvancedOpen.value;
  return settingMatches('connectors.autoReconnect');
});
const showChat = computed(() => panelShown('chat', `${t('settings.category.chat')} ${t('settings.chatKeywords')}`));
const showTeam = computed(() => panelShown('team', `${t('hub.category')} ${t('hub.keywords')} ${t('access.settings.keywords')} ${t('settings.sections.team.proposals')}`));
const showAppBehavior = computed(() => desktopClient.value && category.value === 'app' && !normalizedQuery.value);
const showWelcomeRow = computed(() => desktopClient.value && panelShown('app', `${t('settings.category.app')} ${t('settings.welcome.label')} ${t('settings.welcome.description')} ${t('settings.welcomeKeywords')}`));
const showUpdates = computed(() => desktopClient.value && panelShown('app', `${t('update.category')} ${t('update.versions.keywords')} ${t('settings.appKeywords')}`));
const showSshMachine = computed(() => desktopClient.value && panelShown('remote', `${t('remote.category')} ${t('remote.def.ssh.label')} ${t('remote.def.ssh.keywords')} remote.ssh ${valueTextOf('remote.ssh')}`));
const showThemePalette = computed(() => panelShown('appearance', `${t('settings.category.appearance')} ${t('settings.palette.keywords')}`));
const showDockLayout = computed(() => panelShown('appearance', `${t('settings.category.appearance')} ${t('settings.layout.keywords')}`));
const voiceSettingKeywords = computed(() =>
  SETTING_KEYS.filter((key) => SETTINGS[key].category === 'voice' && (desktopClient.value || !LOCAL_VOICE_KEYS.has(key)))
    .map((key) => `${key} ${t(SETTINGS[key].label)} ${t(SETTINGS[key].description)} ${valueTextOf(key)}`)
    .join(' '),
);
const showVoice = computed(() => panelShown('voice', `${t('voice.category')} ${t('voice.keywords')} ${voiceSettingKeywords.value}`));
const showModelRates = computed(() => hasBackend && panelShown('sessions', `${t('settings.category.sessions')} ${t('access.rates.label')} ${t('access.rates.keywords')} model_rates rates`));

const groups = computed(() =>
  visibleCategories.value
    .map((entry) => {
      const keys = SETTING_KEYS.filter((key) => {
        const def = SETTINGS[key];
        if (def.category !== entry.id || key === 'remote.ssh' || key === 'remote.enabled' || def.category === 'voice') return false;
        if (!settingVisible(key)) return false;
        if (!normalizedQuery.value) {
          if (key === 'app.launchAtLogin' || key === 'window.closeToTray') return false;
          return entry.id === category.value;
        }
        return settingMatches(key);
      });
      const sectionMeta = sectionMetaFor(entry.id);
      const sections = sectionMeta.length
        ? sectionMeta
            .map((meta) => ({
              ...meta,
              keys: keys.filter((key) => {
                const def = SETTINGS[key];
                return 'section' in def && def.section === meta.id;
              }),
            }))
            .filter((section) => section.keys.length > 0)
        : [];
      return { ...entry, keys, sections };
    })
    .filter((group) => group.keys.length > 0),
);

function applyCategory(id: CategoryId) {
  category.value = id;
  query.value = '';
  rawMode.value = false;
  picked.value = true;
}

function backToCategories() {
  picked.value = false;
  query.value = '';
  rawMode.value = false;
}

function pickCategory(id: CategoryId) {
  void withViewTransition(() => applyCategory(id));
}

function toggleRaw() {
  void withViewTransition(() => {
    rawMode.value = !rawMode.value;
  });
}

function openRulesView() {
  dismissFirstRun();
  clearSettingsHashIfOwned();
  void leaveSettings().then(() => openRules());
}

const EXPLICIT_SECTION_CATEGORIES: Readonly<Record<string, CategoryId>> = {
  'factory-pre-review': 'factory',
  hub: 'team',
  machines: 'team',
  'model-access': 'team',
  proposals: 'team',
  startup: 'app',
  welcome: 'app',
  updates: 'app',
  ssh: 'remote',
  palette: 'appearance',
  layout: 'appearance',
  rates: 'sessions',
  keymap: 'keymap',
};

const SECTION_CATEGORIES = (() => {
  const map = new Map<string, CategoryId>();
  for (const entry of CATEGORIES) {
    for (const section of sectionMetaFor(entry.id)) {
      if (!map.has(section.id)) map.set(section.id, entry.id);
    }
  }
  for (const key of SETTING_KEYS) {
    const def = SETTINGS[key];
    if (def.category === 'internal') continue;
    if ('section' in def && def.section && !map.has(def.section)) map.set(def.section, def.category);
  }
  for (const [sectionId, owner] of Object.entries(EXPLICIT_SECTION_CATEGORIES)) {
    map.set(sectionId, owner);
  }
  return map;
})();

function decodeHashPart(value: string): string {
  try {
    return decodeURIComponent(value).trim();
  } catch {
    return value.trim();
  }
}

function resolveCategoryForSection(sectionId: string): CategoryId | null {
  const direct = visibleCategories.value.find((item) => item.id === sectionId);
  if (direct) return direct.id;
  const owner = SECTION_CATEGORIES.get(sectionId);
  if (!owner) return null;
  return visibleCategories.value.some((item) => item.id === owner) ? owner : null;
}

function resolveHashTarget(rawHash: string): { category: CategoryId; section: string | null } | null {
  const stripped = decodeHashPart(rawHash.replace(/^#/, ''));
  if (!stripped || stripped === 'main-content') return null;
  const slash = stripped.indexOf('/');
  if (slash !== -1) {
    const catPart = decodeHashPart(stripped.slice(0, slash));
    const secPart = decodeHashPart(stripped.slice(slash + 1));
    const entry = visibleCategories.value.find((item) => item.id === catPart);
    if (!entry) return null;
    return { category: entry.id, section: secPart || null };
  }
  const direct = visibleCategories.value.find((item) => item.id === stripped);
  if (direct) return { category: direct.id, section: direct.id };
  const owner = resolveCategoryForSection(stripped);
  if (!owner) return null;
  return { category: owner, section: stripped };
}

async function focusSection(sectionId: string) {
  await nextTick();
  const root = contentEl.value;
  if (!root) return;
  const byId = document.getElementById(`settings-section-${sectionId}`);
  const target = byId && root.contains(byId)
    ? byId
    : [...root.querySelectorAll<HTMLElement>('[data-section]')].find((el) => el.dataset.section === sectionId) ?? null;
  if (!target) return;
  if (!target.hasAttribute('tabindex')) target.setAttribute('tabindex', '-1');
  target.scrollIntoView({ behavior: isMotionEnabled() ? 'smooth' : 'auto', block: 'start' });
  target.focus({ preventScroll: true });
}

let consumedRequest = false;
let matchedSettingsHash: string | null = null;

function applyHash(): boolean {
  const raw = window.location.hash;
  const target = resolveHashTarget(raw);
  if (!target) return false;
  matchedSettingsHash = raw;
  applyCategory(target.category);
  if (target.section) void focusSection(target.section);
  return true;
}

function clearSettingsHashIfOwned() {
  if (matchedSettingsHash && window.location.hash === matchedSettingsHash) {
    window.history.replaceState(null, '', `${window.location.pathname}${window.location.search}`);
  }
  matchedSettingsHash = null;
}

function exitSettings() {
  clearSettingsHashIfOwned();
  void leaveSettings();
}

watch(
  [requestedSettingsCategory, requestedSettingsSection],
  ([id, section]) => {
    if (!id && !section) return;
    consumedRequest = true;
    requestedSettingsCategory.value = null;
    requestedSettingsSection.value = null;
    const targetCategory = id
      ? (visibleCategories.value.find((item) => item.id === id)?.id ?? null)
      : section
        ? resolveCategoryForSection(section)
        : null;
    if (targetCategory) applyCategory(targetCategory);
    if (section) void focusSection(section);
  },
  { immediate: true },
);

function onSearchKey(event: KeyboardEvent) {
  if (event.key !== 'Escape' || event.isComposing) return;
  event.preventDefault();
  event.stopPropagation();
  if (query.value) {
    query.value = '';
    return;
  }
  if (event.target instanceof HTMLElement) event.target.blur();
  exitSettings();
}

const dock = useDock();
const backTarget = computed(() => {
  const back = viewBeforeSettings.value;
  if (back?.kind === 'jira') return t('shell.nav.jira');
  if (back?.kind === 'confluence') return t('shell.nav.confluence');
  return dock.activeTitle.value || '';
});
const backButtonText = computed(() => backTarget.value || t('common.back'));
const backAriaLabel = computed(() => (backTarget.value ? t('settings.backTo', { name: backTarget.value }) : t('common.back')));

const EDITABLE = 'input, textarea, select, [contenteditable]:not([contenteditable="false"]), .cm-editor';
const OPEN_OVERLAY = '[role="dialog"], [role="menu"], .p-overlay-mask, .p-popover, .p-select-overlay, .p-multiselect-overlay, .p-contextmenu';

function hasOpenOverlay(): boolean {
  return [...document.querySelectorAll(OPEN_OVERLAY)].some((overlay) => {
    if (overlay.closest('[inert], [aria-hidden="true"]')) return false;
    return overlay.getClientRects().length > 0 && getComputedStyle(overlay).visibility !== 'hidden';
  });
}

function onEscape(event: KeyboardEvent) {
  if (dialogPreview.value) return;
  if (event.key !== 'Escape' || event.defaultPrevented || event.isComposing) return;
  if (event.target instanceof Element && event.target.closest(EDITABLE)) return;
  if (hasOpenOverlay()) return;
  exitSettings();
}

function onHashChange() {
  applyHash();
}

onMounted(() => {
  window.addEventListener('keydown', onEscape);
  window.addEventListener('hashchange', onHashChange);
  if (!consumedRequest && window.location.hash) applyHash();
});
onUnmounted(() => {
  window.removeEventListener('keydown', onEscape);
  window.removeEventListener('hashchange', onHashChange);
});

function onShellVisibility(visible: boolean) {
  if (dialogPreview.value && !visible) exitSettings();
}
</script>

<template>
  <component
    :is="dialogPreview ? VDialog : 'div'"
    v-bind="dialogPreview ? { visible: true, modal: true, showHeader: false, dismissableMask: true, class: 'settings-preview-dialog', 'aria-label': t('settings.title') } : { class: 'inline-settings' }"
    @update:visible="onShellVisibility"
  >
  <section class="page" data-testid="settings-view" :data-detail="headerHidden" :data-preview="preview" :aria-label="t('settings.title')">
    <header class="header vr-toolbar vr-master-only">
      <VButton
        v-if="!dialogPreview"
        v-tooltip="backAriaLabel"
        class="back"
        size="small"
        text
        severity="secondary"
        :aria-label="backAriaLabel"
        data-testid="settings-back"
        @click="exitSettings()"
      >
        <ArrowLeft :size="14" />
        <span v-if="!phone" class="back-label vr-truncate">{{ backButtonText }}</span>
      </VButton>
      <span v-if="!dialogPreview && !phone" class="divider" role="separator" aria-orientation="vertical" />
      <h1 class="vr-wide-only"><SlidersHorizontal :size="16" />{{ t('settings.title') }}</h1>
      <label class="search">
        <Search :size="16" aria-hidden="true" />
        <VInputText v-model="query" class="search-input vr-outline-field" :placeholder="t('settings.search')" :aria-label="t('settings.search')" data-testid="settings-search" @keydown="onSearchKey" />
      </label>
      <div v-if="preview" class="preview-switch" role="group" :aria-label="t('settings.layoutPreview.label')">
        <VButton type="button" size="small" severity="secondary" :outlined="preview === 'column'" :text="preview !== 'column'" :label="t('settings.layoutPreview.column')" :aria-pressed="preview === 'column'" data-testid="settings-preview-column" @click="selectSettingsPreview('column')" />
        <VButton type="button" size="small" severity="secondary" :outlined="dialogPreview" :text="!dialogPreview" :label="t('settings.layoutPreview.dialog')" :aria-pressed="dialogPreview" data-testid="settings-preview-dialog" @click="selectSettingsPreview('dialog')" />
      </div>
      <VButton
        :aria-label="rawMode ? t('settings.backToSettings') : t('settings.openJson')"
        :label="phone ? undefined : rawMode ? t('settings.backToSettings') : t('settings.openJson')"
        size="small"
        severity="secondary"
        data-testid="settings-open-json"
        @click="toggleRaw"
      >
        <template #icon><FileJson :size="14" /></template>
      </VButton>
      <span v-if="!phone || canOpenExternal" v-tooltip="canOpenExternal ? t('settings.openExternalTitle') : t('settings.appOnly')" class="hint-host">
        <VButton :label="preview ? undefined : t('settings.openExternal')" :aria-label="t('settings.openExternal')" :class="{ 'vr-compact-icon': preview }" size="small" severity="secondary" text :disabled="!canOpenExternal" data-testid="settings-open-external" @click="openExternal">
          <template #icon><ExternalLink :size="14" /></template>
        </VButton>
      </span>
      <VIconButton
        v-if="dialogPreview"
        class="preview-close"
        :label="backAriaLabel"
        data-testid="settings-back"
        @click="exitSettings()"
      >
        <template #icon><X :size="14" /></template>
      </VIconButton>
    </header>

    <div class="notices">
      <VMessage v-if="parseError" severity="error" data-testid="settings-parse-error">
        {{ t('settings.parseError') }} {{ describeFailure(parseError) }}
      </VMessage>
      <VMessage v-if="issues.length" severity="warn" data-testid="settings-issues">{{ t('settings.issues') }} {{ issues.join('; ') }}</VMessage>
      <VMessage v-if="ioError" severity="error" data-testid="settings-io-error">{{ ioError }}</VMessage>
    </div>

    <div class="body vr-master-detail" :data-detail="showDetail">
      <nav class="categories vr-master" :aria-label="t('settings.categoriesLabel')">
        <template v-if="phone">
          <div v-for="group in categoryGroups" :key="group.id" class="nav-group">
            <h2 class="nav-group-label">{{ group.label }}</h2>
            <div class="category-card">
              <VRowButton
                v-for="option in group.options"
                :key="option.value"
                class="category"
                :data-testid="`settings-category-${option.value}`"
                @click="pickCategory(option.value)"
              >
                <template #leading><component :is="CATEGORY_ICONS[option.value]" :size="20" /></template>
                {{ option.label }}
                <template #trailing><ChevronRight class="forward" :size="16" /></template>
              </VRowButton>
            </div>
          </div>
        </template>
        <VListbox v-else flat fill :filter="false" :model-value="activeCategory" :groups="categoryGroups" :label="t('settings.categoriesLabel')" test-id="settings-category" @update:model-value="pickCategory($event as CategoryId)">
          <template #option="{ option }">
            <component :is="CATEGORY_ICONS[option.value as CategoryId]" :size="14" />
            {{ option.label }}
          </template>
        </VListbox>
      </nav>

      <div ref="contentEl" class="content vr-detail vt-detail">
        <BackBar v-if="!normalizedQuery" class="vr-phone-only" :title="detailTitle" @back="backToCategories" />
        <SettingsJsonEditor v-if="rawMode" name="settings.json" :text="text" :save="saveText" />
        <KeymapPanel v-else-if="showKeymap" />
        <div v-else class="list" :class="{ locked: parseError }" data-testid="settings-list">
          <section v-if="showConnectors || showConnectorReconnect" id="settings-section-connectors" data-section="connectors" class="group" data-testid="settings-connectors">
            <ConnectorsPanel v-if="showConnectors" />
            <SectionToggle v-if="!normalizedQuery" :label="t('settings.connectorAdvanced')" :expanded="connectorAdvancedOpen" aria-controls="connectors-advanced-settings" data-testid="connectors-advanced" @click="connectorAdvancedOpen = !connectorAdvancedOpen" />
            <div v-if="showConnectorReconnect" id="connectors-advanced-settings" data-testid="connectors-reconnect-setting">
              <SettingRow setting-key="connectors.autoReconnect" />
            </div>
          </section>
          <section v-if="showProviders" id="settings-section-providers" data-section="providers" class="group" data-testid="settings-providers">
            <h2 v-if="normalizedQuery">{{ t('settings.category.providers') }}</h2>
            <ProvidersPanel />
          </section>
          <section v-if="showRouter" id="settings-section-router" data-section="router" class="group" data-testid="settings-router">
            <h2 v-if="phone && normalizedQuery">{{ t('settings.category.router') }}</h2>
            <RouterPanel :factory="false" :routing="true" />
          </section>
          <FactorySettings v-if="showFactory" />
          <section v-if="showFactory" id="settings-section-factory-pre-review" data-section="factory-pre-review" class="group factory-pre-review" data-testid="settings-factory-pre-review">
            <RouterPanel :factory="true" :routing="false" />
          </section>
          <section v-if="showChat" id="settings-section-chat" data-section="chat" class="group" data-testid="settings-chat">
            <ChatBridgePanel />
          </section>
          <section v-if="showTeam" id="settings-section-team" data-section="team" class="group team-sections" data-testid="settings-team">
            <div id="settings-section-hub" data-section="hub" tabindex="-1" class="subsection">
              <h2 class="section-heading">
                <span>{{ t('settings.sections.team.hub') }}</span>
                <VTag class="section-badge" :value="t('settings.scope.org')" severity="contrast" rounded />
              </h2>
              <HubAdminPanel />
            </div>
            <div v-if="hasBackend" id="settings-section-machines" data-section="machines" tabindex="-1" class="subsection">
              <h2 class="section-heading">
                <span>{{ t('settings.sections.team.machines') }}</span>
                <VTag class="section-badge" :value="t('settings.scope.org')" severity="contrast" rounded />
              </h2>
              <MachinesPanel />
            </div>
            <div id="settings-section-model-access" data-section="model-access" tabindex="-1" class="subsection">
              <h2 class="section-heading">
                <span>{{ t('settings.sections.team.modelAccess') }}</span>
                <VTag class="section-badge" :value="t('settings.scope.orgWorkspace')" severity="contrast" rounded />
              </h2>
              <ModelAccessPanel />
            </div>
            <div id="settings-section-proposals" data-section="proposals" tabindex="-1" class="subsection">
              <h2 class="section-heading">
                <span>{{ t('settings.sections.team.proposals') }}</span>
                <VTag class="section-badge" :value="t('settings.scope.org')" severity="contrast" rounded />
              </h2>
              <SettingField :label="t('settings.sections.team.proposals')" :details="t('settings.proposals.description')" scope="org" data-testid="settings-org-proposals">
                <VButton size="small" severity="secondary" :label="t('settings.proposals.action')" data-testid="settings-open-rules" @click="openRulesView" />
              </SettingField>
            </div>
          </section>
          <section v-if="showRemote" id="settings-section-remote" data-section="remote" class="group" data-testid="settings-remote">
            <h2 v-if="normalizedQuery">{{ t('remote.category') }}</h2>
            <SettingRow v-if="showRemoteEnabledAbove" setting-key="remote.enabled" />
            <RemotePanel />
            <PushToggle v-if="!isDesktop" />
          </section>
          <section v-if="showAppBehavior" id="settings-section-startup" data-section="startup" class="group" data-testid="settings-app-behavior">
            <h2>{{ t('settings.startupAndWindow') }}</h2>
            <SettingRow setting-key="app.launchAtLogin" />
            <SettingRow setting-key="window.closeToTray" />
          </section>
          <section v-if="showWelcomeRow" id="settings-section-welcome" data-section="welcome" class="group" data-testid="settings-welcome">
            <h2 v-if="normalizedQuery">{{ t('settings.category.app') }}</h2>
            <SettingField :label="t('settings.welcome.label')" :details="t('settings.welcome.description')" scope="client">
              <VButton size="small" severity="secondary" :label="t('settings.welcome.action')" data-testid="settings-open-welcome" @click="reopenFirstRun" />
            </SettingField>
          </section>
          <section v-if="showUpdates" id="settings-section-updates" data-section="updates" class="group" data-testid="settings-updates">
            <h2>{{ t('update.category') }}</h2>
            <UpdatesPanel />
          </section>
          <section v-for="group in groups" :key="group.id" v-auto-animate :id="`settings-section-group-${group.id}`" :data-section="group.id" class="group">
            <h2 v-if="normalizedQuery">{{ t(group.label) }}</h2>
            <template v-if="group.sections.length">
              <section v-for="section in group.sections" :key="section.id" :id="`settings-section-${section.id}`" :data-section="section.id" tabindex="-1" class="subsection">
                <h3>{{ t(section.label) }}</h3>
                <SettingRow v-for="key in section.keys" :key="key" :setting-key="key" />
              </section>
            </template>
            <template v-else>
              <template v-for="key in group.keys" :key="key">
                <SettingRow :setting-key="key" />
                <ThemePaletteRow v-if="key === 'theme' && showThemePalette" />
              </template>
              <ThemePaletteRow v-if="group.id === 'appearance' && !group.keys.includes('theme') && showThemePalette" />
            </template>
          </section>
          <section v-if="showThemePalette && !groups.some((group) => group.id === 'appearance')" id="settings-section-palette" data-section="palette" class="group"><ThemePaletteRow /></section>
          <section v-if="showSshMachine" id="settings-section-ssh" data-section="ssh" class="group" data-testid="settings-ssh-machine">
            <h2 v-if="normalizedQuery">{{ t('remote.category') }}</h2>
            <SshMachineRow />
          </section>
          <section v-if="showDockLayout" id="settings-section-layout" data-section="layout" class="group" data-testid="settings-dock-layout">
            <DockLayoutRow />
          </section>
          <section v-if="showVoice" id="settings-section-voice" data-section="voice" class="group" data-testid="settings-voice">
            <h2 v-if="normalizedQuery">{{ t('voice.category') }}</h2>
            <VoiceSettingsPanel />
          </section>
          <section v-if="showModelRates" id="settings-section-rates" data-section="rates" tabindex="-1" class="group" data-testid="settings-model-rates">
            <ModelRatesRow />
          </section>
          <section v-if="showKeymapInSearch" id="settings-section-keymap" data-section="keymap" class="group" data-testid="settings-keymap-search">
            <h2>{{ t('settings.category.keymap') }}</h2>
            <KeymapPanel embedded :search-query="keymapCategoryMatches ? '' : query" />
          </section>
          <p v-if="!groups.length && !showFactory && !showConnectors && !showConnectorReconnect && !showProviders && !showRouter && !showChat && !showTeam && !showRemote && !showKeymapInSearch && !showVoice && !showModelRates && !showAppBehavior && !showWelcomeRow && !showUpdates && !showDockLayout && !showSshMachine && !showThemePalette" class="empty" data-testid="settings-empty">{{ t('settings.empty') }}</p>
        </div>
      </div>
    </div>
  </section>
  </component>
</template>

<style scoped>
.inline-settings {
  display: flex;
  flex: 1;
  min-width: 0;
  min-height: 0;
}

:global(.settings-preview-dialog.p-dialog) {
  width: min(58rem, calc(100vw - 3rem));
  max-height: calc(100dvh - 3rem);
}

:global(.settings-preview-dialog > .p-dialog-content) {
  display: flex;
  min-height: 0;
  padding: 0;
}

.page[data-preview='dialog'] {
  height: min(42rem, calc(100dvh - 3rem));
}

.page[data-preview='dialog'] .categories {
  overflow: auto;
}

.page[data-preview] .header {
  flex-wrap: wrap;
  gap: var(--vr-space-2);
  padding-block: var(--vr-space-2);
}

.preview-close {
  margin-inline-start: auto;
}

.preview-switch {
  display: inline-flex;
  flex: none;
  gap: var(--vr-space-1);
}

.page[data-preview] .list > * {
  width: min(100%, 42rem);
  margin-inline: auto;
}

.page[data-preview] .list :deep(.vr-field > :last-child) {
  flex-basis: 13rem;
}

.page {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  color: var(--vr-color-text);
}

.header {
  display: flex;
  align-items: center;
  padding: var(--vr-space-4) var(--vr-page-gutter);
  border-bottom: 1px solid var(--vr-color-border);
}

.back {
  flex: none;
  max-width: 14rem;
}

.hint-host {
  display: inline-flex;
}

.divider {
  flex: none;
  align-self: center;
  width: 1px;
  height: 1rem;
  margin: 0 var(--vr-space-3);
  background: var(--vr-color-border-strong);
}

h1 {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  margin: 0 var(--vr-space-4) 0 0;
  font-size: var(--vr-font-size-lg);
  font-weight: 600;
}

.search {
  --vr-outline-padding-start: calc(var(--vr-space-2) * 2 + var(--vr-space-4));
  position: relative;
  display: flex;
  flex: 1 1 12rem;
  align-items: center;
  max-width: 28rem;
  color: var(--vr-color-text-muted);
}

.search svg {
  position: absolute;
  inset-inline-start: var(--vr-space-2);
  pointer-events: none;
}

.search-input {
  width: 100%;
}

.notices {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.notices:not(:empty) {
  padding: var(--vr-space-3) var(--vr-page-gutter) 0;
}

.body {
  display: grid;
  flex: 1;
  grid-template-columns: minmax(12rem, max-content) minmax(0, 1fr);
  grid-template-rows: minmax(0, 1fr);
  min-height: 0;
}

:root[data-vr-viewport='phone'] .page {
  --vr-size-control: var(--vr-size-touch);
  --vr-size-row-touch: var(--vr-size-touch);
}
:root[data-vr-viewport='phone'] .header {
  flex-wrap: nowrap;
  padding: 4px var(--vr-space-4) var(--vr-space-3);
  border: none;
}
:root[data-vr-viewport='phone'] .header > button {
  flex: 0 0 var(--vr-size-touch);
  height: var(--vr-size-touch);
  padding: 0;
  border-radius: 50%;
  background: var(--vr-phone-control);
  color: var(--vr-color-text);
  border: none;
}
:root[data-vr-viewport='phone'] .header > button :deep(svg) { width: 20px; height: 20px; }
:root[data-vr-viewport='phone'] .search { min-width: 0; }
:root[data-vr-viewport='phone'] .search-input { min-width: 0; border-radius: var(--vr-radius-full); }
:root[data-vr-viewport='phone'] .categories {
  min-height: 0;
  gap: var(--vr-space-3);
  overflow-y: auto;
  padding: var(--vr-space-2) var(--vr-space-4) var(--vr-space-6);
  border: none;
}
.nav-group {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
}
.nav-group-label {
  margin: 0;
  padding-inline: var(--vr-space-4);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
  text-transform: uppercase;
}
.category-card {
  display: flex;
  flex-direction: column;
  overflow: hidden;
  border-radius: 24px;
  background: var(--vr-phone-control);
}
.categories .category {
  flex: none;
  gap: 12px;
  min-height: 52px;
  padding: 0 16px;
  border-radius: 0;
  background: transparent;
  font: 400 max(16px, 1.05rem)/1.4 var(--vr-font-family);
}
.categories .category:active { background: var(--vr-color-nav-active); }
.category + .category { border-top: 1px solid var(--vr-color-border); }
.forward { color: var(--vr-color-text-muted); }

.categories {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  padding: var(--vr-space-4) var(--vr-space-3);
  border-right: 1px solid var(--vr-color-border);
  overflow-y: auto;
}

.content {
  display: flex;
  flex-direction: column;
  min-width: 0;
  min-height: 0;
}

.list {
  flex: 1;
  min-height: 0;
  padding: var(--vr-space-2) var(--vr-page-gutter) var(--vr-space-6);
  overflow-y: auto;
}

.list :deep(.vr-field) {
  padding-block: var(--vr-space-2);
}

.list.locked {
  opacity: 0.6;
  pointer-events: none;
}

.group h2,
.subsection h3 {
  margin: var(--vr-space-4) 0 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
  text-transform: uppercase;
}

.subsection:focus {
  outline: none;
}

.subsection:focus-visible,
[data-section]:focus-visible {
  outline: 2px solid var(--vr-color-focus);
  outline-offset: 4px;
  border-radius: var(--vr-radius-sm);
}

.section-heading {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.section-badge {
  flex: none;
  font-size: var(--vr-font-size-2xs);
  font-weight: 500;
  text-transform: none;
}

.team-sections {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
}

.factory-pre-review {
  margin-top: var(--vr-space-3);
}

.empty {
  margin: var(--vr-space-6) 0;
  color: var(--vr-color-text-muted);
}
</style>
