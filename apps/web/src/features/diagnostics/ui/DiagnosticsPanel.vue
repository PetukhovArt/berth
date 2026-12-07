<script setup lang="ts">
import { shallowRef } from 'vue';
import { Activity, CheckCircle2, Copy, ExternalLink, Github, Save, TriangleAlert } from '../../../shared/ui/icons';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VMessage, VTextarea } from '../../../shared/ui/kit';
import { isDesktop, openUrl } from '../../../bridge';
import { fsOpenExternal } from '../../../shared/api/fs';
import { useSettings } from '../../../shared/config/settings/store';
import { buildError, buildReport, building, report, reportIssue, saveReport } from '../model/report';

type Outcome = { kind: 'copied' } | { kind: 'saved'; path: string } | { kind: 'sent'; full: boolean } | { kind: 'failed'; error: string };
const outcome = shallowRef<Outcome | null>(null);
const confirming = shallowRef(false);
const { values: settings } = useSettings();

async function build() {
  outcome.value = null;
  confirming.value = false;
  await buildReport();
}

async function send() {
  confirming.value = false;
  const text = report.value?.text;
  if (!text) return;
  const issue = reportIssue(text);
  try {
    if (!issue.full) await navigator.clipboard.writeText(text);
    await openUrl(issue.url);
    outcome.value = { kind: 'sent', full: issue.full };
  } catch (error) {
    outcome.value = { kind: 'failed', error: String(error) };
  }
}

async function copy() {
  const text = report.value?.text;
  if (!text) return;
  try {
    await navigator.clipboard.writeText(text);
    outcome.value = { kind: 'copied' };
  } catch (error) {
    outcome.value = { kind: 'failed', error: String(error) };
  }
}

async function save() {
  const text = report.value?.text;
  if (!text) return;
  try {
    outcome.value = { kind: 'saved', path: await saveReport(text) };
  } catch (error) {
    outcome.value = { kind: 'failed', error: String(error) };
  }
}

function open(path: string) {
  fsOpenExternal(path).catch((error: unknown) => {
    outcome.value = { kind: 'failed', error: String(error) };
  });
}
</script>

<template>
  <div class="panel" data-testid="diagnostics-panel">
    <p class="description">{{ t('diagnostics.intro') }}</p>
    <VMessage v-if="!settings['diagnostics.send']" severity="info" size="small" data-testid="diagnostics-not-sent">{{ t('diagnostics.notSent') }}</VMessage>
    <VMessage v-if="!isDesktop" severity="warn" size="small" data-testid="diagnostics-desktop-only">{{ t('diagnostics.desktopOnly') }}</VMessage>
    <template v-else>
      <div class="actions">
        <VButton size="small" :label="building ? t('diagnostics.building') : report ? t('diagnostics.rebuild') : t('diagnostics.build')" :disabled="building" data-testid="diagnostics-build" @click="build">
          <template #icon><Activity :size="14" aria-hidden="true" /></template>
        </VButton>
        <VButton size="small" severity="secondary" :label="t('diagnostics.copy')" :disabled="!report || building" data-testid="diagnostics-copy" @click="copy">
          <template #icon><Copy :size="14" aria-hidden="true" /></template>
        </VButton>
        <VButton size="small" severity="secondary" :label="t('diagnostics.save')" :disabled="!report || building" data-testid="diagnostics-save" @click="save">
          <template #icon><Save :size="14" aria-hidden="true" /></template>
        </VButton>
        <VButton v-if="settings['diagnostics.send']" size="small" severity="secondary" :label="t('diagnostics.send')" :disabled="!report || building || confirming" data-testid="diagnostics-send" @click="confirming = true">
          <template #icon><Github :size="14" aria-hidden="true" /></template>
        </VButton>
      </div>
      <VMessage v-if="confirming && report && settings['diagnostics.send']" severity="warn" size="small" data-testid="diagnostics-send-confirm">
        <span class="saved">
          <span>{{ t('diagnostics.sendConfirm') }}</span>
          <VButton size="small" :label="t('diagnostics.sendConfirmButton')" data-testid="diagnostics-send-open" @click="send" />
          <VButton size="small" text severity="secondary" :label="t('common.cancel')" data-testid="diagnostics-send-cancel" @click="confirming = false" />
        </span>
      </VMessage>
      <VMessage v-if="buildError" severity="error" size="small" data-testid="diagnostics-error">{{ t('diagnostics.failed', { error: buildError }) }}</VMessage>
      <VMessage v-if="outcome?.kind === 'failed'" severity="error" size="small" data-testid="diagnostics-outcome">{{ outcome.error }}</VMessage>
      <VMessage v-else-if="outcome?.kind === 'copied'" severity="success" size="small" data-testid="diagnostics-outcome">{{ t('diagnostics.copied') }}</VMessage>
      <VMessage v-else-if="outcome?.kind === 'sent'" severity="info" size="small" data-testid="diagnostics-outcome">{{ outcome.full ? t('diagnostics.sent') : t('diagnostics.sentPartial') }}</VMessage>
      <VMessage v-else-if="outcome?.kind === 'saved'" severity="success" size="small" data-testid="diagnostics-outcome">
        <span class="saved">
          <span class="path">{{ t('diagnostics.saved', { path: outcome.path }) }}</span>
          <VButton size="small" text severity="secondary" :label="t('diagnostics.open')" data-testid="diagnostics-open" @click="open(outcome.path)">
            <template #icon><ExternalLink :size="14" aria-hidden="true" /></template>
          </VButton>
        </span>
      </VMessage>
      <template v-if="report">
        <section class="sources" :aria-label="t('diagnostics.sources')" data-testid="diagnostics-sources">
          <span class="label">{{ t('diagnostics.sources') }}</span>
          <ul>
            <li v-for="entry in report.sources" :key="entry.source" :data-available="entry.available" :data-testid="`diagnostics-source-${entry.source}`">
              <CheckCircle2 v-if="entry.available" class="ok" :size="14" aria-hidden="true" />
              <TriangleAlert v-else class="missing" :size="14" aria-hidden="true" />
              <span>{{ t(`diagnostics.source.${entry.source}`) }}</span>
              <span class="state">{{ entry.available ? t('diagnostics.available') : t('diagnostics.unavailable') }}</span>
            </li>
          </ul>
        </section>
        <label class="preview">
          <span class="label">{{ t('diagnostics.preview') }}</span>
          <VTextarea class="text" :model-value="report.text" readonly rows="18" spellcheck="false" data-testid="diagnostics-preview" />
        </label>
      </template>
    </template>
  </div>
</template>

<style scoped>
.panel {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  padding: var(--vr-space-4) 0;
}

.description {
  margin: 0;
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}

.saved {
  display: inline-flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
}

.path {
  overflow-wrap: anywhere;
}

.label {
  font-weight: 600;
}

.sources ul {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  margin: var(--vr-space-2) 0 0;
  padding: 0;
  list-style: none;
}

.sources li {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
}

.state {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.ok {
  color: var(--vr-color-success);
}

.missing {
  color: var(--vr-color-text-subtle);
}

.preview {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
}

.text {
  width: 100%;
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-xs);
  white-space: pre;
}
</style>
