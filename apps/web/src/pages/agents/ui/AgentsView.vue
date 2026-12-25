<script setup lang="ts">
import { defineAsyncComponent } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { SessionPanel } from '../../../widgets/terminal';
import { useIsPhone } from '../../../shared/ui/kit';
import { useDock } from '../../../shared/model/dock';
import { useSessionDock, isSessionRef, isHarness, useBerth } from '../../../entities/session';
import { openIssue } from '../../../entities/jira-issue';
import { FactoryPreview, previewActive } from '../../../widgets/factory-panel';
import { BaseNotice, NewSessionForm, cancelCreate, creatingIn, onCreated } from '../../../features/new-session';
import { ProjectActions } from '../../../features/manage-workspace';
import { NewSessionDictation } from '../../../features/voice-input';
import { ArchitectureView } from '../../../features/architecture';
import { SessionViews } from '../../../features/session-view-switch';
import { DockArea } from '../../../widgets/dock';
import { HistoryHeader, ResumeNotice, SessionHeader } from '../../../widgets/session-header';
import { SessionInspector } from '../../../widgets/session-inspector';
import { ContextualHint } from '../../../widgets/getting-started';
import { FirstRun, LaunchScreen, isFirstRun, useLaunch } from '../../../widgets/first-run';

const ChangeRequestView = defineAsyncComponent(() => import('../../../widgets/change-request').then((m) => m.ChangeRequestView));
const WorktreeChanges = defineAsyncComponent(() => import('../../../widgets/worktree-changes').then((m) => m.WorktreeChanges));
const JiraIssueView = defineAsyncComponent(() => import('../../../widgets/jira-browser').then((m) => m.JiraIssueView));
const ConversationView = defineAsyncComponent(() => import('../../../widgets/conversation').then((m) => m.ConversationView));
const SearchView = defineAsyncComponent(() => import('../../../widgets/search').then((m) => m.SearchView));
const RulesView = defineAsyncComponent(() => import('../../../widgets/rule-canvas').then((m) => m.RulesView));
const WorkView = defineAsyncComponent(() => import('../../../widgets/work-canvas').then((m) => m.WorkView));
const FactoryView = defineAsyncComponent(() => import('../../../widgets/factory-panel').then((m) => m.FactoryView));
const MetricsPanel = defineAsyncComponent(() => import('../../../widgets/metrics').then((m) => m.MetricsPanel));
const ChannelPanel = defineAsyncComponent(() => import('./ChannelPanel.vue'));
const AppPanel = defineAsyncComponent(() => import('../../../widgets/app-panel').then((m) => m.AppPanel));
const AppList = defineAsyncComponent(() => import('../../../widgets/app-panel').then((m) => m.AppList));
const MarkdownFile =defineAsyncComponent(() => import('../../../widgets/markdown-file').then((m) => m.MarkdownFile));
const HtmlFile = defineAsyncComponent(() => import('../../../widgets/html-file').then((m) => m.HtmlFile));

localStorage.removeItem('berth.agents.layout');
localStorage.removeItem('berth.agents.explorer.expanded');

const berth = useBerth();
const launch = useLaunch(berth);
const dock = useDock();
const sessions = useSessionDock();
const { onReady } = dock.useHost();
const mobile = useIsPhone();
const { activeKey } = dock;
const str = (value: unknown) => (typeof value === 'string' ? value : '');
</script>

<template>
  <div v-if="!berth" class="unavailable" data-testid="berth-banner" data-state="unavailable">{{ t('agents.unavailable') }}</div>
  <LaunchScreen v-else-if="launch.kind !== 'ready'" :launch="launch" @retry="berth.retryConnection" />
  <FirstRun v-else-if="isFirstRun(berth.entities.value)" />
  <div v-else class="workbench" data-testid="workbench">
    <h1 v-if="!mobile" class="sr-only">{{ t('shell.nav.agents') }}</h1>
    <DockArea :active-key="activeKey" @ready="onReady">
      <template #panel-session="{ params, api }">
        <div class="session">
          <SessionHeader :panel="api" :active="activeKey === api.id" />
          <ResumeNotice :panel="api" />
          <SessionViews class="body" :panel-id="api.id">
            <template #channel="{ channel }"><ChannelPanel :key="channel" class="pane vr-fade-in" :channel="channel" :panel="api" data-testid="session-channel-view" /></template>
            <template #terminal><SessionPanel v-if="isSessionRef(params.session)" class="vr-fade-in" :session="params.session" :panel="api" /></template>
            <template #chat="{ harness, sessionId, terminal }"><ConversationView :key="`${harness}:${sessionId}`" class="pane" :harness="harness" :session-id="sessionId" :terminal="terminal" :panel-id="api.id" :panel="api" data-testid="session-chat-view" /></template>
            <template #mr="{ mr }"><ChangeRequestView class="pane vr-fade-in" :connector="mr.connector" :project="mr.project" :number="mr.number" :panel="api" data-testid="session-mr-view" /></template>
            <template #diff="{ path, status, session }"><WorktreeChanges class="pane" :path="path" :status="status" :session="session" data-testid="session-diff-view" /></template>
          </SessionViews>
        </div>
      </template>
      <template #panel-review="{ params, api }">
        <ChangeRequestView v-if="typeof params.connector === 'string' && typeof params.project === 'string' && typeof params.number === 'number'" class="vr-fade-in" :connector="params.connector" :project="params.project" :number="params.number" :panel="api" />
      </template>
      <template #panel-architecture="{ params }">
        <ArchitectureView
          v-if="str(params.connector) && str(params.project) && typeof params.number === 'number' && str(params.repo)"
          class="vr-fade-in"
          :connector="str(params.connector)"
          :project="str(params.project)"
          :number="params.number"
          :repo="str(params.repo)"
          :target="str(params.target)"
        />
      </template>
      <template #panel-issue="{ params }">
        <JiraIssueView v-if="typeof params.connector === 'string' && typeof params.key === 'string'" class="vr-fade-in" :connector="params.connector" :issue-key="params.key" @open="(ref) => openIssue(ref.connector, ref.key)" />
      </template>
      <template #panel-conversation="{ params, api }">
        <div v-if="isHarness(params.harness) && typeof params.id === 'string'" class="session">
          <HistoryHeader :panel="api" :active="activeKey === api.id" :harness="params.harness" :session-id="params.id" />
          <SessionViews class="body" :panel-id="api.id">
            <template #chat="{ harness, sessionId }"><ConversationView class="vr-fade-in" :harness="harness" :session-id="sessionId" :panel-id="api.id" :panel="api" /></template>
            <template #mr="{ mr }"><ChangeRequestView class="pane vr-fade-in" :connector="mr.connector" :project="mr.project" :number="mr.number" :panel="api" data-testid="session-mr-view" /></template>
            <template #diff="{ path, status, session }"><WorktreeChanges class="pane" :path="path" :status="status" :session="session" data-testid="session-diff-view" /></template>
          </SessionViews>
        </div>
      </template>
      <template #panel-metrics>
        <MetricsPanel class="vr-fade-in" />
      </template>
      <template #panel-search>
        <SearchView class="vr-fade-in" />
      </template>
      <template #panel-rules="{ api }">
        <RulesView class="vr-fade-in" :panel="api" />
      </template>
      <template #panel-work="{ api }">
        <WorkView class="vr-fade-in" :panel="api" />
      </template>
      <template #panel-factory="{ api }">
        <FactoryPreview v-if="previewActive" page="graph" />
        <FactoryView v-else class="vr-fade-in" :panel="api" />
      </template>
      <template #panel-apps>
        <AppList class="vr-fade-in" />
      </template>
      <template #panel-app="{ params }">
        <AppPanel v-if="typeof params.name === 'string'" class="vr-fade-in" :name="params.name" />
      </template>
      <template #panel-channel="{ params, api }">
        <ChannelPanel v-if="typeof params.key === 'string'" class="vr-fade-in" :channel="params.key" :local="params.local === true" :panel="api" />
      </template>
      <template #panel-markdown="{ params, api }">
        <MarkdownFile v-if="typeof params.path === 'string'" class="vr-fade-in" :path="params.path" :hash="typeof params.hash === 'string' ? params.hash : ''" @open-file="(path, hash) => sessions.openFile(path, { hash, from: api.id })" />
      </template>
      <template #panel-html="{ params }">
        <HtmlFile v-if="typeof params.path === 'string'" class="vr-fade-in" :path="params.path" />
      </template>
    </DockArea>
    <SessionInspector v-if="!mobile" />
    <NewSessionForm v-if="creatingIn" :key="creatingIn.worktree ?? ''" :worktree="creatingIn.worktree" :project-locked="creatingIn.projectLocked" :prompt="creatingIn.prompt" :uploads="creatingIn.uploads" :auto-start-provider="creatingIn.autoStartProvider" @close="cancelCreate" @created="onCreated">
      <template #addProject="{ workspaceId }">
        <ProjectActions :workspace-id="workspaceId" primary />
      </template>
      <template #dictation="dictation">
        <NewSessionDictation :model-value="dictation.prompt" :active="dictation.active" :disabled="dictation.disabled"
          @update:model-value="dictation.updatePrompt" @update:active="dictation.updateActive" @edit="dictation.edit" />
      </template>
    </NewSessionForm>
    <ContextualHint />
    <BaseNotice />
  </div>
</template>

<style scoped>
.unavailable {
  margin: auto;
  color: var(--vr-color-text-muted);
}

.workbench {
  position: relative;
  display: flex;
  min-width: 0;
  min-height: 0;
  flex: 1;
}

.session {
  display: flex;
  flex-direction: column;
  height: 100%;
  min-height: 0;
}

.body {
  flex: 1;
  min-height: 0;
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}
</style>
