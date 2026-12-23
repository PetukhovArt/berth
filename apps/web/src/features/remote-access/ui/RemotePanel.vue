<script setup lang="ts">
import { onMounted, shallowRef, useTemplateRef } from 'vue';
import { Copy, Download, Network, Plus, RefreshCw, ShieldAlert, Smartphone, Trash2 } from '../../../shared/ui/icons';
import { VButton, VInputText, VMessage, VSelect, vTooltip } from '../../../shared/ui/kit';
import { invoke, isDesktop, openUrl } from '../../../bridge';
import { describeError } from '../../../shared/api/connectors/api';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { useSettings } from '../../../shared/config/settings/store';
import { useScope, visibleInterval } from '../../../shared/lib/scope';
import ConfirmPopover from '../../../shared/ui/ConfirmPopover.vue';

type Problem = { kind: 'tailscale_missing' } | { kind: 'serve_failed'; message: string } | { kind: 'bind_failed'; message: string } | { kind: 'token_store'; message: string };
type Scope = 'full' | 'read_only';
type ClientInfo = { id: number; address: string; agent: string; device: string; connected_at: number };
type DeviceInfo = { id: number; name: string; scope: Scope | { session: string }; created_at: number };
type Confirmation = { kind: 'regenerate' } | { kind: 'revoke'; device: DeviceInfo };
const qrSource = (svg: string) => `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`;

type Pairing = { url: string; qr_svg: string | null };
type RemoteStatus = {
  enabled: boolean;
  running: boolean;
  problem: Problem | null;
  urls: string[];
  pairing_url: string | null;
  qr_svg: string | null;
  clients: ClientInfo[];
  devices: DeviceInfo[];
};

const POLL_MS = 2000;
const COPIED_MS = 1500;
const TAILSCALE_DOWNLOAD_URL = 'https://tailscale.com/download';

const { t, formatDate } = useI18n();
const settings = useSettings();
const status = shallowRef<RemoteStatus | null>(null);
const failure = shallowRef<string | null>(null);
const busy = shallowRef(false);
const copied = shallowRef<string | null>(null);
const deviceName = shallowRef('');
const deviceScope = shallowRef<Scope>('read_only');
const issued = shallowRef<Pairing | null>(null);
const dismissedPairing = shallowRef<string | null>(null);
const confirmation = shallowRef<Confirmation | null>(null);
const confirmPopover = useTemplateRef<InstanceType<typeof ConfirmPopover>>('confirmPopover');
const scope = useScope();
let copyTimer: ReturnType<typeof setTimeout>;
let statusLoad = 0;
scope.add(() => clearTimeout(copyTimer));

async function load() {
  const generation = ++statusLoad;
  try {
    const next = await scope.load(invoke<RemoteStatus>('remote_status'));
    if (generation !== statusLoad) return;
    status.value = next;
    failure.value = null;
  } catch (e) {
    if (generation === statusLoad) failure.value = describeError(e);
  }
}

async function regenerate() {
  busy.value = true;
  try {
    status.value = await scope.load(invoke<RemoteStatus>('remote_regenerate_token'));
    issued.value = null;
    dismissedPairing.value = null;
    failure.value = null;
  } catch (e) {
    failure.value = describeError(e);
  } finally {
    busy.value = false;
  }
}

async function addDevice() {
  busy.value = true;
  statusLoad++;
  try {
    issued.value = await invoke<Pairing>('remote_add_device', { name: deviceName.value, scope: deviceScope.value });
    deviceName.value = '';
    failure.value = null;
    await load();
  } catch (e) {
    failure.value = describeError(e);
  } finally {
    busy.value = false;
  }
}

async function revokeDevice(id: number) {
  busy.value = true;
  try {
    status.value = await scope.load(invoke<RemoteStatus>('remote_revoke_device', { id }));
    failure.value = null;
  } catch (e) {
    failure.value = describeError(e);
  } finally {
    busy.value = false;
  }
}

async function copy(url: string) {
  try {
    await scope.load(navigator.clipboard.writeText(url));
    clearTimeout(copyTimer);
    copied.value = url;
    copyTimer = setTimeout(() => (copied.value = null), COPIED_MS);
  } catch (e) {
    failure.value = describeError(e);
  }
}

function ask(event: Event, action: Confirmation) {
  confirmation.value = action;
  if (event.currentTarget instanceof HTMLElement) confirmPopover.value?.show(event.currentTarget);
}

async function confirmAction() {
  const action = confirmation.value;
  if (!action || busy.value) return;
  confirmation.value = null;
  confirmPopover.value?.hide();
  statusLoad++;
  if (action.kind === 'regenerate') await regenerate();
  else await revokeDevice(action.device.id);
}

function problemText(problem: Problem): string {
  if (problem.kind === 'tailscale_missing') return t('remote.panel.problem.tailscale_missing');
  return t(`remote.panel.problem.${problem.kind}`, { message: problem.message });
}

const since = (ms: number) => t('remote.panel.connectedAt', { time: formatDate(ms, { timeStyle: 'medium' }) });

onMounted(() => {
  if (!isDesktop) return;
  void load();
  visibleInterval(scope, POLL_MS, () => { if (!busy.value) void load(); });
});
</script>

<template>
  <div class="remote" data-testid="remote-panel">
    <VMessage severity="warn" data-testid="remote-warning">
      <strong class="warning-title"><ShieldAlert :size="14" />{{ t('remote.panel.warningTitle') }}</strong>
      {{ t('remote.panel.warning') }}
    </VMessage>
    <template v-if="!isDesktop">
      <p class="muted">{{ t('remote.panel.desktopOnly') }}</p>
    </template>
    <template v-else-if="status">
      <VMessage v-if="status.problem" severity="error" data-testid="remote-problem">{{ problemText(status.problem) }}</VMessage>
      <div v-if="status.problem?.kind === 'tailscale_missing'" class="actions" data-testid="remote-tailscale-actions">
        <VButton size="small" :label="t('remote.panel.installTailscale')" data-testid="remote-install-tailscale" @click="openUrl(TAILSCALE_DOWNLOAD_URL)">
          <template #icon><Download :size="14" /></template>
        </VButton>
        <VButton size="small" severity="secondary" :label="t('remote.panel.useLan')" data-testid="remote-use-lan" @click="settings.set('remote.bind', 'lan')">
          <template #icon><Network :size="14" /></template>
        </VButton>
      </div>
      <VMessage v-if="failure" severity="error">{{ failure }}</VMessage>
      <p v-if="!status.enabled" class="muted" data-testid="remote-off">{{ t('remote.panel.off') }}</p>
      <p v-else-if="!status.running && !status.problem" class="muted">{{ t('remote.panel.starting') }}</p>
      <template v-if="status.running">
        <p class="state" data-testid="remote-running">{{ t('remote.panel.running') }}</p>
        <div class="pairing">
          <img v-if="status.qr_svg && status.pairing_url !== dismissedPairing" class="qr" :src="qrSource(status.qr_svg)" :alt="t('remote.panel.qrLabel')" data-testid="remote-qr" />
          <div class="details">
            <h3>{{ t('remote.panel.addresses') }}</h3>
            <ul class="urls">
              <li v-for="url in status.urls" :key="url"><code>{{ url }}</code></li>
            </ul>
            <template v-if="status.pairing_url && status.pairing_url !== dismissedPairing">
              <h3>{{ t('remote.panel.pairing') }}</h3>
              <code class="link" data-testid="remote-pairing-url">{{ status.pairing_url }}</code>
              <p class="muted">{{ t('remote.panel.pairingHint') }}</p>
              <div class="actions">
                <VButton size="small" severity="secondary" :label="t(copied === status.pairing_url ? 'remote.panel.copied' : 'remote.panel.copy')" data-testid="remote-copy" @click="copy(status.pairing_url)">
                  <template #icon><Copy :size="14" /></template>
                </VButton>
                <VButton size="small" text severity="secondary" :label="t('remote.panel.dismiss')" data-testid="remote-dismiss" @click="dismissedPairing = status.pairing_url" />
                <VButton v-tooltip="t('remote.panel.regenerateHint')" size="small" severity="danger" :label="t('remote.panel.regenerate')" :disabled="busy" data-testid="remote-regenerate" @click="ask($event, { kind: 'regenerate' })">
                  <template #icon><RefreshCw :size="14" /></template>
                </VButton>
              </div>
            </template>
            <div v-else-if="status.pairing_url" class="actions">
              <VButton size="small" severity="secondary" :label="t('remote.panel.showPairing')" data-testid="remote-show-pairing" @click="dismissedPairing = null" />
            </div>
          </div>
        </div>
        <h3>{{ t('remote.panel.devices') }}</h3>
        <ul class="clients" data-testid="remote-devices">
          <li v-for="device in status.devices" :key="device.id" :data-testid="`remote-device-${device.id}`">
            <Smartphone :size="14" />
            <span class="agent vr-truncate">{{ device.name }}</span>
            <span class="muted">{{ t(`remote.panel.scope.${typeof device.scope === 'string' ? device.scope : 'session'}`) }}</span>
            <VButton size="small" severity="danger" :label="t('remote.panel.revoke')" :disabled="busy" data-testid="remote-revoke" @click="ask($event, { kind: 'revoke', device })">
              <template #icon><Trash2 :size="14" /></template>
            </VButton>
          </li>
        </ul>
        <div class="actions">
          <VInputText v-model="deviceName" :placeholder="t('remote.panel.deviceName')" data-testid="remote-device-name" />
          <VSelect
            v-model="deviceScope"
            :options="[
              { value: 'read_only', label: t('remote.panel.scope.read_only') },
              { value: 'full', label: t('remote.panel.scope.full') },
            ]"
            option-label="label"
            option-value="value"
            data-testid="remote-device-scope"
          />
          <VButton size="small" :label="t('remote.panel.addDevice')" :disabled="busy || !deviceName.trim()" data-testid="remote-add-device" @click="addDevice">
            <template #icon><Plus :size="14" /></template>
          </VButton>
        </div>
        <div v-if="issued" class="pairing" data-testid="remote-issued">
          <img v-if="issued.qr_svg" class="qr" :src="qrSource(issued.qr_svg)" :alt="t('remote.panel.qrLabel')" />
          <div class="details">
            <code class="link" data-testid="remote-issued-url">{{ issued.url }}</code>
            <p class="muted">{{ t('remote.panel.issuedHint') }}</p>
            <div class="actions">
              <VButton size="small" severity="secondary" :label="t(copied === issued.url ? 'remote.panel.copied' : 'remote.panel.copy')" data-testid="remote-issued-copy" @click="copy(issued.url)">
                <template #icon><Copy :size="14" /></template>
              </VButton>
              <VButton size="small" text severity="secondary" :label="t('remote.panel.dismiss')" data-testid="remote-issued-dismiss" @click="issued = null" />
            </div>
          </div>
        </div>
        <h3>{{ t('remote.panel.clients') }}</h3>
        <ul v-if="status.clients.length" class="clients" data-testid="remote-clients">
          <li v-for="client in status.clients" :key="client.id">
            <Smartphone :size="14" />
            <span>{{ client.device }}</span>
            <code>{{ client.address }}</code>
            <span v-tooltip="client.agent" class="muted agent vr-truncate">{{ client.agent }}</span>
            <span class="muted">{{ since(client.connected_at) }}</span>
          </li>
        </ul>
        <p v-else class="muted">{{ t('remote.panel.noClients') }}</p>
        <ConfirmPopover ref="confirmPopover"
          :question="confirmation?.kind === 'revoke' ? t('remote.panel.revokeQuestion', { name: confirmation.device.name }) : t('remote.panel.regenerateQuestion')"
          :confirm-label="t(confirmation?.kind === 'revoke' ? 'remote.panel.revoke' : 'remote.panel.regenerate')"
          testid="remote-confirm" @confirm="confirmAction" />
      </template>
    </template>
  </div>
</template>

<style scoped>
.remote {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-3);
  padding: var(--vr-space-4) 0;
}

.warning-title {
  display: inline-flex;
  align-items: center;
  gap: var(--vr-space-1);
  margin-right: var(--vr-space-1);
}

.muted {
  margin: 0;
  color: var(--vr-color-text-muted);
}

.state {
  margin: 0;
  font-weight: 600;
}

.pairing {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-4);
  align-items: flex-start;
}

.qr {
  display: block;
  flex: none;
  box-sizing: border-box;
  width: 220px;
  height: auto;
  padding: var(--vr-space-2);
  border-radius: var(--vr-radius-md);
}

.details {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: var(--vr-space-2);
  min-width: 16rem;
}

h3 {
  margin: var(--vr-space-2) 0 0;
  font-size: var(--vr-font-size-xs);
  font-weight: 600;
  color: var(--vr-color-text-muted);
  text-transform: uppercase;
}

.urls,
.clients {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-1);
  margin: 0;
  padding: 0;
  list-style: none;
}

.clients li {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
}

.link {
  word-break: break-all;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}
</style>
