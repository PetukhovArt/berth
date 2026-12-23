<script setup lang="ts">
import { computed, onMounted, onUnmounted, shallowRef, watch } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { useAiAccounts, type AiKind, type AiStatus, type AiView } from '../../../shared/api/connectors/ai';
import { ProjectActions } from '../../../features/manage-workspace';
import { AiAccounts } from '../../../features/manage-providers';
import { addProject, HarnessIcon, useBerth } from '../../../entities/session';
import { describeError, openUrl, useConnectors, type Detected } from '../../../shared/api/connectors/api';
import { historyProjects, type HistoryProject } from '../../../shared/api/fs';
import { isDesktop } from '../../../bridge';
import { copyText } from '../../../shared/lib/atlassian';
import { withTilde } from '../../../shared/lib/homePath';
import { openSettings } from '../../../shared/model/nav';
import { chordJoiner, hostPlatform, loadHostPlatform, modifierGlyphs, onlyPrimaryPressed, primaryModifier } from '../../../shared/lib/platform';
import { Check, Copy, ExternalLink, RefreshCw, Smartphone, Users } from '../../../shared/ui/icons';
import { VButton, VCheckbox, VIconButton, VMessage, vTooltip } from '../../../shared/ui/kit';
import { activityLabel } from '../model/activity';
import { dismissFirstRun } from '../../../shared/model/firstRun';
import { dismissPhoneRow, phoneRowDismissed } from '../model/dismissed';

const STATUS = {
  signed_in: 'connectors.ai.status.signedIn',
  signed_out: 'workbench.firstRun.agentSignedOut',
  not_installed: 'workbench.firstRun.agentNotInstalled',
  rejected: 'connectors.ai.status.rejected',
  unreachable: 'connectors.ai.status.unreachable',
  error: 'connectors.ai.status.error',
  unchecked: 'connectors.ai.status.unchecked',
} as const satisfies Record<AiStatus, string>;

const INSTALL_PAGES: Partial<Record<AiKind, string>> = {
  claude: 'https://docs.claude.com/en/docs/claude-code/setup',
  codex: 'https://github.com/openai/codex',
  antigravity: 'https://antigravity.google/docs/getting-started',
  grok_build: 'https://docs.x.ai/build',
};

const INSTALL_COMMANDS: Partial<Record<AiKind, { windows: string; unix: string }>> = {
  claude: {
    windows: 'irm https://claude.ai/install.ps1 | iex',
    unix: 'curl -fsSL https://claude.ai/install.sh | bash',
  },
  codex: {
    windows: 'irm https://chatgpt.com/codex/install.ps1 | iex',
    unix: 'curl -fsSL https://chatgpt.com/codex/install.sh | sh',
  },
  antigravity: {
    windows: 'irm https://antigravity.google/cli/install.ps1 | iex',
    unix: 'curl -fsSL https://antigravity.google/cli/install.sh | bash',
  },
  grok_build: {
    windows: 'irm https://x.ai/cli/install.ps1 | iex',
    unix: 'curl -fsSL https://x.ai/cli/install.sh | bash',
  },
};

const CLI_KINDS = new Set<AiKind>(['claude', 'codex', 'antigravity', 'grok_build']);
const PREVIEW = 3;
const RANK: Record<AiStatus, number> = { signed_in: 0, signed_out: 1, rejected: 1, error: 1, unreachable: 1, unchecked: 1, not_installed: 2 };

const berth = useBerth();
const { accounts, checking, refresh, check, login } = useAiAccounts();

const cli = computed(() => accounts.value.filter((a) => a.method === 'cli' && CLI_KINDS.has(a.kind)).sort((a, b) => RANK[a.status] - RANK[b.status]));
const apiKeys = computed(() => accounts.value.filter((a) => a.method === 'key'));
const apiKeyKinds = computed(() => apiKeys.value.map((a) => a.kind));
const readyCount = computed(() => cli.value.filter((a) => a.status === 'signed_in').length);
const hasReadyAgent = computed(() => readyCount.value > 0);
const hasSavedApiKey = computed(() => apiKeys.value.some((a) => a.status === 'signed_in'));
const canContinue = computed(() => hasReadyAgent.value || hasSavedApiKey.value);
const showApiKeys = computed(() => apiKeyKinds.value.length > 0 && (!hasReadyAgent.value || apiKeys.value.some((a) => a.status !== 'signed_out')));
const agentsHint = computed(() => {
  if (hasReadyAgent.value) return t('workbench.firstRun.agentsReady', { count: readyCount.value });
  if (hasSavedApiKey.value) return t('workbench.firstRun.agentsApiKeyOnly');
  return t('workbench.firstRun.agentsNone');
});
const nextHint = computed(() => (hasSavedApiKey.value ? t('workbench.firstRun.apiKeyNeedsCli') : t('workbench.firstRun.nextStep')));
const workspaceId = computed(() => berth?.tree.value[0]?.id);

const { connectors, detected, add: addConnector, list: listConnectors, detect: detectConnectors } = useConnectors();

const found = shallowRef<HistoryProject[]>([]);
const selected = shallowRef<Set<string>>(new Set());
const adding = shallowRef(false);
const projectErrors = shallowRef<Map<string, string>>(new Map());
const hostErrors = shallowRef<Map<string, string>>(new Map());

function pathKey(path: string): string {
  if (!path) return '';
  const trimmed = path.trim();
  if (/^[a-zA-Z]:[\\/]/.test(trimmed) || trimmed.startsWith('\\\\') || /^\/\/[^/]+\/[^/]+/.test(trimmed)) {
    const normalized = trimmed.replace(/\\/g, '/').toLowerCase();
    if (/^[a-z]:\/+$/.test(normalized)) return `${normalized.slice(0, 2)}/`;
    return normalized.replace(/\/+$/, '') || '//';
  }
  return path.replace(/\/+$/, '') || '/';
}
const known = computed(() => {
  const keys = new Set<string>();
  for (const project of berth?.entities.value.projects.values() ?? []) {
    if (project.repo_path) keys.add(pathKey(project.repo_path));
  }
  for (const wt of berth?.entities.value.worktrees.values() ?? []) {
    keys.add(pathKey(wt.path));
  }
  return keys;
});
watch(known, (keys) => {
  if (!projectErrors.value.size) return;
  let changed = false;
  const next = new Map(projectErrors.value);
  for (const key of next.keys()) {
    if (keys.has(key)) {
      next.delete(key);
      changed = true;
    }
  }
  if (changed) projectErrors.value = next;
});
const projects = computed(() => {
  const byKey = new Map<string, HistoryProject>();
  for (const project of found.value) {
    const key = pathKey(project.path);
    if (known.value.has(key)) continue;
    const existing = byKey.get(key);
    if (!existing) {
      byKey.set(key, project);
      continue;
    }
    const preferred = project.last_active > existing.last_active ? project : existing;
    byKey.set(key, {
      ...preferred,
      conversations: existing.conversations + project.conversations,
      last_active: Math.max(existing.last_active, project.last_active),
      harnesses: [...new Set([...existing.harnesses, ...project.harnesses])],
    });
  }
  return [...byKey.values()].sort((a, b) => b.last_active - a.last_active);
});
const picked = computed(() => projects.value.filter((p) => selected.value.has(pathKey(p.path))));
const failedProjects = computed(() => projects.value.filter((p) => projectErrors.value.has(pathKey(p.path))));
const failedCount = computed(() => failedProjects.value.length);
const expanded = shallowRef(false);
const shown = computed(() => (expanded.value ? projects.value : projects.value.slice(0, PREVIEW)));
const forges = computed(() => connectors.value.filter((c) => (c.kind === 'github' || c.kind === 'gitlab') && c.status === 'ok'));

const hostOf = (url: string) => {
  try {
    return new URL(url).host;
  } catch {
    return url;
  }
};
const signedIn = (account: string | undefined) => (account ? t('workbench.firstRun.signedInAs', { account }) : t('workbench.firstRun.signedIn'));

const hostKey = (d: Detected) => `${d.kind}:${d.base_url}`;
const hosts = computed(() => detected.value.filter((d) => d.kind === 'github' || d.kind === 'gitlab'));
const selectedHosts = shallowRef<Set<string>>(new Set());
const hostsToAdd = computed(() => hosts.value.filter((d) => selectedHosts.value.has(hostKey(d))));
const hostVia = (d: Detected) => {
  const cliName = d.kind === 'github' ? 'gh' : 'glab';
  return d.account ? t('workbench.firstRun.hostVia', { cli: cliName, account: d.account }) : t('workbench.firstRun.hostViaNoAccount', { cli: cliName });
};

function toggleHost(d: Detected, on: boolean) {
  const key = hostKey(d);
  const next = new Set(selectedHosts.value);
  if (on) next.add(key);
  else next.delete(key);
  selectedHosts.value = next;
  if (!on && hostErrors.value.has(key)) {
    const nextErrors = new Map(hostErrors.value);
    nextErrors.delete(key);
    hostErrors.value = nextErrors;
  }
}

function toggle(path: string, on: boolean) {
  const key = pathKey(path);
  const next = new Set(selected.value);
  if (on) next.add(key);
  else next.delete(key);
  selected.value = next;
  if (!on && projectErrors.value.has(key)) {
    const nextErrors = new Map(projectErrors.value);
    nextErrors.delete(key);
    projectErrors.value = nextErrors;
  }
}

async function importProjects(list: HistoryProject[]): Promise<void> {
  const id = workspaceId.value;
  if (!id || !list.length) return;
  const nextSelected = new Set(selected.value);
  const nextErrors = new Map(projectErrors.value);
  for (const key of nextErrors.keys()) {
    if (known.value.has(key)) nextErrors.delete(key);
  }
  for (const project of list) {
    const key = pathKey(project.path);
    nextErrors.delete(key);
    try {
      await addProject(id, { path: project.path, name: null, createMissing: false });
      nextSelected.delete(key);
    } catch (e) {
      nextErrors.set(key, describeError(e));
    }
  }
  selected.value = nextSelected;
  projectErrors.value = nextErrors;
}

async function retryFailed() {
  if (!workspaceId.value || adding.value || !failedProjects.value.length) return;
  adding.value = true;
  try {
    await importProjects(failedProjects.value);
  } finally {
    adding.value = false;
  }
}

async function start(withoutAgent = false) {
  if (adding.value || (!withoutAgent && (!workspaceId.value || !canContinue.value))) return;
  if (picked.value.length > 0 && !workspaceId.value) return;
  adding.value = true;
  try {
    await importProjects(picked.value);
    const nextHostErrors = new Map<string, string>();
    const nextSelectedHosts = new Set(selectedHosts.value);
    for (const host of hostsToAdd.value) {
      const key = hostKey(host);
      try {
        await addConnector({ kind: host.kind, baseUrl: host.base_url, label: hostOf(host.base_url), auth: 'cli', token: null, email: null });
        nextSelectedHosts.delete(key);
      } catch (e) {
        nextHostErrors.set(key, t('workbench.firstRun.hostConnectError', { host: hostOf(host.base_url), detail: describeError(e) }));
      }
    }
    selectedHosts.value = nextSelectedHosts;
    hostErrors.value = nextHostErrors;
    if (failedCount.value === 0 && nextHostErrors.size === 0) dismissFirstRun();
  } finally {
    adding.value = false;
  }
}

function skip() {
  dismissFirstRun();
}

function continueWithoutAgent() {
  if (adding.value) return;
  if (picked.value.length > 0 || hostsToAdd.value.length > 0) {
    void start(true);
    return;
  }
  skip();
}

const tone = (status: AiStatus) => (status === 'signed_in' ? 'ok' : status === 'rejected' || status === 'error' ? 'error' : 'idle');
const state = (a: AiView) => (a.status === 'signed_in' ? [t('workbench.firstRun.ready'), a.account, a.plan].filter(Boolean).join(' · ') : t(STATUS[a.status]));

const installCommand = (kind: AiKind): string | null => {
  const spec = INSTALL_COMMANDS[kind];
  if (!spec) return null;
  return hostPlatform.value.os === 'windows' ? spec.windows : spec.unix;
};

const waitingInstall = shallowRef(false);
const copiedKind = shallowRef<AiKind | null>(null);
let copyTimer: ReturnType<typeof setTimeout> | undefined;

async function copyInstallCommand(kind: AiKind) {
  const cmd = installCommand(kind);
  if (!cmd) return;
  await copyText(cmd);
  copiedKind.value = kind;
  waitingInstall.value = true;
  if (copyTimer) clearTimeout(copyTimer);
  copyTimer = setTimeout(() => {
    copiedKind.value = null;
  }, 1800);
}

function install(a: AiView) {
  const page = INSTALL_PAGES[a.kind];
  if (!page) return;
  waitingInstall.value = true;
  void openUrl(page);
}

function recheckAfterInstall() {
  if (!waitingInstall.value) return;
  waitingInstall.value = false;
  void check();
}

const firstHostError = computed(() => hostErrors.value.values().next().value ?? null);

const primaryLabel = computed(() => {
  if (adding.value) return t('workbench.firstRun.adding');
  if (!hasReadyAgent.value && hasSavedApiKey.value) {
    return picked.value.length ? t('workbench.firstRun.addAndContinue', { count: picked.value.length }) : t('workbench.firstRun.continue');
  }
  return picked.value.length ? t('workbench.firstRun.addAndStart', { count: picked.value.length }) : t('workbench.firstRun.start');
});
const startKey = `${modifierGlyphs[primaryModifier]}${chordJoiner}Enter`;

function onKey(event: KeyboardEvent) {
  if (event.key !== 'Enter' || event.isComposing || !onlyPrimaryPressed(event)) return;
  event.preventDefault();
  if (canContinue.value && workspaceId.value) void start();
}

onMounted(() => {
  void loadHostPlatform();
  void refresh();
  void listConnectors();
  void detectConnectors();
  window.addEventListener('keydown', onKey);
  window.addEventListener('focus', recheckAfterInstall);
  historyProjects()
    .then((list) => {
      found.value = list;
      selected.value = new Set();
    })
    .catch(() => undefined);
});

onUnmounted(() => {
  if (copyTimer) clearTimeout(copyTimer);
  window.removeEventListener('keydown', onKey);
  window.removeEventListener('focus', recheckAfterInstall);
});
</script>

<template>
  <section class="first-run" data-testid="first-run">
    <div class="scroll">
      <div class="content">
        <header class="head">
          <h1 class="heading" data-testid="first-run-title">{{ t('workbench.firstRun.title') }}</h1>
          <p class="lead" data-testid="first-run-lead">{{ t('workbench.firstRun.lead') }}</p>
        </header>
        <div class="block">
          <div class="title-row">
            <h2 class="title">
              {{ hasReadyAgent ? t('workbench.firstRun.agents') : t('workbench.firstRun.agentsSetUp') }}
              <span class="hint">{{ agentsHint }}</span>
            </h2>
            <VButton
              class="title-link"
              size="small"
              text
              severity="secondary"
              :disabled="checking"
              :loading="checking"
              :label="checking ? t('workbench.firstRun.checking') : t('workbench.firstRun.checkAgain')"
              data-testid="first-run-check-again"
              @click="check"
            >
              <template v-if="!checking" #icon><RefreshCw :size="14" /></template>
            </VButton>
          </div>
          <ul class="agents" data-testid="first-run-agents">
            <li v-for="a in cli" :key="a.kind" class="agent agent-cli" :data-status="a.status" :data-testid="`first-run-agent-${a.kind}`">
              <div class="agent-main">
                <span class="tile" :data-kind="a.kind" aria-hidden="true">
                  <HarnessIcon :harness="a.kind" :size="16" />
                </span>
                <span class="info">
                  <span class="name">{{ a.label }}</span>
                  <span class="state" :data-tone="tone(a.status)">{{ state(a) }}</span>
                </span>
                <VButton
                  v-if="a.status === 'not_installed' && INSTALL_PAGES[a.kind]"
                  :label="t('workbench.firstRun.installDocs')"
                  size="small"
                  severity="secondary"
                  text
                  :data-testid="`first-run-install-${a.kind}`"
                  @click="install(a)"
                >
                  <template #icon><ExternalLink :size="12" /></template>
                </VButton>
                <VButton v-else-if="a.status === 'signed_out' && isDesktop" :label="t('workbench.firstRun.signIn')" size="small" :data-testid="`first-run-sign-in-${a.kind}`" @click="login(a.kind)" />
              </div>
              <div v-if="a.status === 'not_installed' && installCommand(a.kind)" class="install-cmd" :data-testid="`first-run-install-cmd-${a.kind}`">
                <code class="cmd-text vr-truncate">{{ installCommand(a.kind) }}</code>
                <VIconButton
                  class="cmd-copy"
                  :label="copiedKind === a.kind ? t('workbench.firstRun.copied') : t('workbench.firstRun.copyCommand')"
                  :data-testid="`first-run-copy-${a.kind}`"
                  @click="copyInstallCommand(a.kind)"
                >
                  <template #icon>
                    <Check v-if="copiedKind === a.kind" :size="14" />
                    <Copy v-else :size="14" />
                  </template>
                </VIconButton>
              </div>
            </li>
          </ul>
          <div v-if="showApiKeys" class="api-keys-box" data-testid="first-run-api-keys">
            <h3 class="sub-title">{{ t('workbench.firstRun.apiKeyFallback') }}</h3>
            <p v-if="!hasReadyAgent" class="api-key-note" data-testid="first-run-api-key-note">{{ t('workbench.firstRun.apiKeyNeedsCli') }}</p>
            <AiAccounts :kinds="apiKeyKinds" inline show-labels class="api-keys" />
          </div>
        </div>
        <div v-if="projects.length" class="block">
          <div class="title-row">
            <h2 class="title">{{ t('workbench.firstRun.projects') }} <span class="hint">{{ t('workbench.firstRun.projectsHint') }}</span></h2>
            <VButton
              v-if="projects.length > PREVIEW"
              link
              size="small"
              class="title-link"
              :aria-expanded="expanded"
              :label="expanded ? t('workbench.firstRun.showFewer') : t('workbench.firstRun.reviewAll')"
              data-testid="first-run-review-all"
              @click="expanded = !expanded"
            />
          </div>
          <ul class="agents" data-testid="first-run-projects">
            <li v-for="p in shown" :key="pathKey(p.path)" class="agent project-item" :data-error="projectErrors.has(pathKey(p.path)) || undefined" :data-testid="`first-run-project-${p.name}`">
              <div class="project-row">
                <label class="pick">
                  <VCheckbox :model-value="selected.has(pathKey(p.path))" :disabled="adding" :aria-label="p.name" data-testid="first-run-project-check" @update:model-value="toggle(p.path, $event === true)" />
                  <span class="info">
                    <span class="name">{{ p.name }}</span>
                    <span v-tooltip="p.path" class="path vr-truncate">{{ withTilde(p.path) }}</span>
                  </span>
                </label>
                <span class="state">{{ t('workbench.firstRun.conversations', { count: p.conversations }) }} · {{ activityLabel(p.last_active) }}</span>
              </div>
              <VMessage v-if="projectErrors.has(pathKey(p.path))" class="item-error" severity="error" role="alert" data-testid="first-run-project-error">{{ projectErrors.get(pathKey(p.path)) }}</VMessage>
            </li>
          </ul>
          <ProjectActions v-if="workspaceId" class="add" :workspace-id="workspaceId" />
        </div>
        <div v-else-if="workspaceId" class="block">
          <div class="title-row">
            <h2 class="title">{{ t('workbench.firstRun.projects') }} <span class="hint">{{ t('workbench.firstRun.projectsHint') }}</span></h2>
          </div>
          <ProjectActions class="add" :workspace-id="workspaceId" primary />
        </div>
        <div v-if="forges.length || hosts.length" class="block">
          <div class="title-row">
            <h2 class="title">{{ t('workbench.firstRun.mergeRequests') }} <span class="hint">{{ t('workbench.firstRun.mergeRequestsHint') }}</span></h2>
            <VButton link size="small" class="title-link" :label="t('workbench.firstRun.jiraOrConfluence')" data-testid="first-run-connectors" @click="openSettings('connectors')" />
          </div>
          <ul class="agents" data-testid="first-run-forges">
            <li v-for="c in forges" :key="c.id" class="agent forge" :data-testid="`first-run-forge-${c.id}`">
              <span class="pick">
                <VCheckbox :model-value="true" disabled :aria-label="hostOf(c.base_url)" />
                <span class="name host vr-truncate">{{ hostOf(c.base_url) }}</span>
              </span>
              <span class="state" data-tone="ok">{{ signedIn(c.account?.username) }}</span>
            </li>
            <li v-for="d in hosts" :key="hostKey(d)" class="agent project-item" :data-testid="`first-run-host-${hostOf(d.base_url)}`">
              <div class="project-row forge">
                <label class="pick">
                  <VCheckbox :model-value="selectedHosts.has(hostKey(d))" :disabled="adding" :aria-label="hostOf(d.base_url)" data-testid="first-run-host-check" @update:model-value="toggleHost(d, $event === true)" />
                  <span class="name host vr-truncate">{{ hostOf(d.base_url) }}</span>
                </label>
                <span class="state">{{ hostVia(d) }}</span>
              </div>
              <VMessage v-if="hostErrors.has(hostKey(d))" class="item-error" severity="error" role="alert" data-testid="first-run-host-error">{{ hostErrors.get(hostKey(d)) }}</VMessage>
            </li>
          </ul>
        </div>
        <div v-if="!phoneRowDismissed" class="phone" data-testid="first-run-phone">
          <VButton v-tooltip="t('workbench.firstRun.phoneOpen')" class="phone-open" text severity="secondary" size="small" :label="t('workbench.firstRun.phone')" data-testid="first-run-phone-open" @click="openSettings('remote')">
            <template #icon><Smartphone :size="14" :stroke-width="1.6" /></template>
          </VButton>
          <VButton link size="small" class="title-link" :label="t('workbench.firstRun.phoneLater')" data-testid="first-run-phone-later" @click="dismissPhoneRow" />
        </div>
      </div>
    </div>
    <footer class="footer">
      <div class="footer-secondary">
        <VButton text severity="secondary" size="small" :disabled="adding" :label="t('workbench.firstRun.teamHub')" data-testid="first-run-team-hub" @click="openSettings('team')">
          <template #icon><Users :size="14" /></template>
        </VButton>
        <VButton text severity="secondary" size="small" :disabled="adding" :label="t('workbench.firstRun.startWithoutAgent')" data-testid="first-run-start-without-agent" @click="continueWithoutAgent" />
      </div>
      <span class="spacer vr-wide-only" />
      <div v-if="failedCount > 0" class="retry-row">
        <VMessage severity="error" role="alert" data-testid="first-run-add-error">{{ t('workbench.firstRun.partialImportError', { count: failedCount }) }}</VMessage>
        <VButton size="small" severity="secondary" outlined :disabled="adding" :label="t('workbench.firstRun.retryFailed', { count: failedCount })" data-testid="first-run-retry-failed" @click="retryFailed" />
      </div>
      <VMessage v-else-if="firstHostError" severity="error" role="alert" data-testid="first-run-add-error">{{ firstHostError }}</VMessage>
      <p v-else-if="!hasReadyAgent" class="next" data-testid="first-run-next">{{ nextHint }}</p>
      <VButton severity="contrast" :disabled="!canContinue || adding || !workspaceId" data-testid="first-run-add-selected" @click="start()">
        {{ primaryLabel }}
        <kbd class="key vr-wide-only">{{ startKey }}</kbd>
      </VButton>
    </footer>
  </section>
</template>

<style scoped>
.first-run {
  display: flex;
  flex: 1;
  flex-direction: column;
  min-height: 0;
  min-width: 0;
}

.scroll {
  flex: 1;
  min-height: 0;
  overflow-y: auto;
}

.content {
  display: flex;
  flex-direction: column;
  gap: 24px;
  width: min(100%, 46rem);
  margin: 0 auto;
  padding: 36px var(--vr-space-6) 32px;
}

.head {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.heading {
  margin: 0;
  font-size: var(--vr-font-size-display);
  line-height: 1.2;
  font-weight: 600;
  letter-spacing: -0.01em;
  color: var(--vr-color-text);
}

.lead {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text-muted);
}

.next {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.block {
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-title);
  font-weight: 600;
  color: var(--vr-color-text);
}

.sub-title {
  margin: 0 0 var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
}

.api-key-note {
  margin: 0 0 var(--vr-space-2);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.agents {
  margin: 0;
  padding: 0;
  list-style: none;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-xl);
  background: var(--vr-color-surface);
}

.agent {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-3);
  padding: var(--vr-space-3) var(--vr-space-4);
}

.agent-cli,
.project-item {
  flex-direction: column;
  align-items: stretch;
  gap: var(--vr-space-2);
}

.agent-main,
.project-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-3);
  min-width: 0;
}

.agent + .agent {
  border-top: 1px solid var(--vr-color-border);
}

.tile {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: 28px;
  height: 28px;
  color: var(--vr-color-text);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.tile :deep(.harness) {
  color: inherit;
  border-radius: var(--vr-radius-sm);
}

.install-cmd {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-1) var(--vr-space-3);
  background: var(--vr-color-surface-sunken);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.cmd-text {
  flex: 1;
  min-width: 0;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text);
}

.cmd-copy {
  flex: none;
}

.api-keys-box {
  padding: var(--vr-space-3) var(--vr-space-4);
  background: var(--vr-color-surface);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-xl);
}

.api-keys :deep(.cards) {
  gap: var(--vr-space-2);
}

.title-row {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-3);
}

.host {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-sm);
}

.first-run .title-link {
  flex: none;
  min-height: var(--vr-size-control);
  padding-inline: var(--vr-space-2);
  white-space: nowrap;
}

.phone {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--vr-space-3);
  padding: 12px var(--vr-space-4);
  border: 1px dashed var(--vr-color-border-strong);
  border-radius: var(--vr-radius-xl);
}

.phone-open {
  flex: 1;
  justify-content: flex-start;
  min-width: 0;
}

.agent-main > .info {
  flex: 1;
}

.name {
  color: var(--vr-color-text);
  font-weight: 600;
}

.state {
  flex: none;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.state[data-tone='ok'] {
  color: var(--vr-color-success);
}

.state[data-tone='error'] {
  color: var(--vr-color-danger);
}

.item-error {
  margin: 0;
}

.hint {
  margin-left: 10px;
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  color: var(--vr-color-text-muted);
}

.pick {
  display: flex;
  align-items: center;
  gap: var(--vr-space-3);
  min-width: 0;
}

.info {
  display: flex;
  flex-direction: column;
  min-width: 0;
}

.path {
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-subtle);
}

.add {
  justify-content: flex-start;
}

.footer {
  display: flex;
  flex: none;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-3);
  min-height: 64px;
  padding: var(--vr-space-2) var(--vr-space-6);
  background: var(--vr-color-surface);
  border-top: 1px solid var(--vr-color-border);
}

.footer-secondary {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.retry-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.spacer {
  flex: 1;
}

.key {
  margin-left: var(--vr-space-2);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  opacity: 0.72;
}

:root[data-vr-viewport='phone'] .first-run {
  --vr-size-row-touch: var(--vr-size-touch);
  --vr-size-control: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .first-run :deep(button) {
  min-height: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .cmd-copy {
  min-width: var(--vr-size-touch);
}

:root[data-vr-viewport='phone'] .content {
  padding: var(--vr-space-6) var(--vr-space-4);
}

:root[data-vr-viewport='phone'] .forge,
:root[data-vr-viewport='phone'] .project-row {
  flex-wrap: wrap;
  row-gap: var(--vr-space-1);
}

:root[data-vr-viewport='phone'] .forge .state,
:root[data-vr-viewport='phone'] .project-row .state {
  margin-left: auto;
}

:root[data-vr-viewport='phone'] .title-row {
  align-items: flex-start;
}

:root[data-vr-viewport='phone'] .title-row .hint {
  display: block;
  margin-left: 0;
}

:root[data-vr-viewport='phone'] .footer {
  flex-direction: column-reverse;
  align-items: stretch;
  height: auto;
  padding: var(--vr-space-3) var(--vr-space-4);
}

:root[data-vr-viewport='phone'] .footer-secondary {
  justify-content: space-between;
}
</style>
