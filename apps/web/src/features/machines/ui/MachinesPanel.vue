<script setup lang="ts">
import { onMounted, shallowRef } from 'vue';
import { ChevronRight, Layers, SquareTerminal } from '../../../shared/ui/icons';
import { VButton, VMessage, VRowButton, VTag } from '../../../shared/ui/kit';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { describeError, sandboxReason, useMay } from '../../../entities/session';
import { isDesktop } from '../../../bridge';
import { changeMachine, listMachines, switchMachine, type Machine } from '../model/machines';

const { t, formatDate } = useI18n();
const manage = useMay('machines.manage');
const machines = shallowRef<Machine[]>([]);
const failure = shallowRef<string | null>(null);
const open = shallowRef<string | null>(null);
const busy = shallowRef(false);

const prefixed = (m: Machine, prefix: string) => m.labels.filter((label) => label.startsWith(prefix)).map((label) => label.slice(prefix.length));
const SANDBOX_STATUSES = ['ordered', 'creating', 'booting', 'running', 'destroying'] as const;
const sandboxStatus = (status: string) => (SANDBOX_STATUSES.some((known) => known === status) ? t(`hub.machines.sandbox.status.${status as (typeof SANDBOX_STATUSES)[number]}`) : status);
const minutesLeft = (deadlineAt: number) => Math.max(0, Math.ceil((deadlineAt - Date.now()) / 60_000));

async function load() {
  try {
    const listed = await listMachines();
    machines.value = listed.machines;
    failure.value = listed.error;
  } catch (e) {
    failure.value = describeError(e);
  }
}

async function act(run: () => Promise<void>) {
  busy.value = true;
  try {
    await run();
    await load();
  } catch (e) {
    failure.value = describeError(e);
  } finally {
    busy.value = false;
  }
}

const setTeam = (m: Machine, team: boolean) => act(() => changeMachine({ SetTeam: { machine: m.id, team } }));
const remove = (m: Machine) => act(() => changeMachine({ Remove: { machine: m.id } }));
const attach = (m: Machine) => act(() => switchMachine(m.name));

onMounted(load);
</script>

<template>
  <section class="machines" data-testid="machines-panel">
    <h2 class="title">{{ t('hub.machines.title') }}</h2>
    <VMessage v-if="failure" severity="warn" size="small" data-testid="machines-error">{{ t('hub.machines.failed', { error: failure }) }}</VMessage>
    <ul v-if="machines.length" class="list">
      <li v-for="m in machines" :key="m.id" class="item" :data-testid="`machine-${m.name}`">
        <VRowButton class="row" align="start" :active="open === m.id" :disabled="!m.team" :aria-expanded="m.team ? open === m.id : undefined" :aria-label="t('hub.machines.details', { name: m.name })" @click="open = open === m.id ? null : m.id">
          <template #leading><Layers :size="14" class="muted" /></template>
          <span class="main">
            <span class="head">
              <span class="name">{{ m.me ? t('hub.machines.this', { name: m.name }) : m.name }}</span>
              <VTag :value="t(m.live ? 'hub.machines.live' : 'hub.machines.offline')" :severity="m.live ? 'success' : 'secondary'" rounded />
              <VTag v-if="m.sandbox" :value="sandboxStatus(m.sandbox.status)" :severity="m.sandbox.status === 'running' ? 'success' : m.sandbox.status === 'destroying' ? 'warn' : 'info'" rounded data-testid="machine-sandbox-status" />
              <VTag v-if="m.sandbox" class="mono" :value="m.sandbox.provider" severity="secondary" />
              <VTag v-else-if="m.team" :value="t(`hub.machines.team.${m.team}`)" :severity="m.team === 'team' ? 'info' : m.team === 'offered' ? 'warn' : 'secondary'" rounded />
            </span>
            <span v-if="m.sandbox?.status === 'destroying' && m.sandbox.reason" class="muted">{{ t('hub.machines.sandbox.ending', { reason: sandboxReason(m.sandbox.reason) }) }}</span>
            <span v-if="!m.team" class="muted">{{ t('hub.machines.owner') }}: {{ m.owner }}</span>
            <span v-else class="tags">
              <VTag v-for="label in m.labels" :key="label" class="mono" :value="label" severity="secondary" />
              <span v-if="!m.live" class="muted">{{ t('hub.machines.lastSeen', { time: formatDate(m.lastSeen) }) }}</span>
            </span>
          </span>
          <template v-if="m.team" #trailing>
            <span v-if="m.sandbox" class="mono muted" data-testid="machine-sandbox-left">{{ t('hub.machines.sandbox.left', { minutes: minutesLeft(m.sandbox.deadlineAt) }) }}</span>
            <span v-else class="mono muted">{{ t('hub.machines.agents', { running: m.running, max: m.max }) }}</span>
            <ChevronRight :size="12" class="muted chevron" :data-open="open === m.id" />
          </template>
        </VRowButton>
        <div v-if="open === m.id" class="facts" :data-testid="`machine-facts-${m.name}`">
          <VMessage v-if="m.sandbox?.error" severity="error" size="small" data-testid="machine-sandbox-error">{{ m.sandbox.error }}</VMessage>
          <VMessage v-if="m.containerOff !== null" severity="warn" size="small">{{ t('hub.machines.containerOff', { why: m.containerOff }) }}</VMessage>
          <VMessage v-if="m.max && m.running >= m.max" severity="info" size="small">{{ t('hub.machines.full', { running: m.running, max: m.max }) }}</VMessage>
          <dl>
            <dt>{{ t('hub.machines.owner') }}</dt>
            <dd>{{ m.owner }}</dd>
            <dt>{{ t('hub.machines.labels') }}</dt>
            <dd><VTag v-for="label in m.labels" :key="label" class="mono" :value="label" severity="secondary" /></dd>
            <dt>{{ t('hub.machines.isolation') }}</dt>
            <dd><VTag v-for="kind in prefixed(m, 'isolation:')" :key="kind" class="mono" :value="kind" severity="secondary" /></dd>
            <dt>{{ t('hub.machines.clis') }}</dt>
            <dd><VTag v-for="cli in prefixed(m, 'harness:')" :key="cli" class="mono" :value="cli" severity="secondary" /></dd>
            <dt>{{ t('hub.machines.capacity') }}</dt>
            <dd class="mono">{{ m.running }} / {{ m.max }}</dd>
            <dt>{{ t('hub.machines.projects') }}</dt>
            <dd><VTag v-for="project in m.projects" :key="project" :value="project" severity="secondary" /></dd>
          </dl>
          <div class="actions">
            <VButton v-if="isDesktop && !m.me && !m.sandbox" :label="t('hub.machines.attach')" size="small" severity="secondary" :disabled="busy" data-testid="machine-attach" @click="attach(m)">
              <template #icon><SquareTerminal :size="14" /></template>
            </VButton>
            <VButton v-if="m.team === 'offered' && manage.ok" :label="t('hub.machines.approve')" size="small" severity="secondary" :disabled="busy" data-testid="machine-approve" @click="setTeam(m, true)" />
            <VButton v-if="m.team === 'team'" :label="t('hub.machines.takeBack')" size="small" severity="secondary" :disabled="busy" data-testid="machine-take-back" @click="setTeam(m, false)" />
            <VButton v-if="m.sandbox" :label="t('hub.machines.sandbox.stop')" size="small" severity="danger" text :disabled="busy || m.sandbox.status === 'destroying'" data-testid="machine-sandbox-stop" @click="remove(m)" />
            <VButton v-else :label="t('hub.machines.remove')" size="small" severity="danger" text :disabled="busy" data-testid="machine-remove" @click="remove(m)" />
          </div>
        </div>
      </li>
    </ul>
  </section>
</template>

<style scoped>
.machines {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-4) 0;
  border-bottom: 1px solid var(--vr-color-border);
}

.title {
  margin: 0;
  font-size: var(--vr-font-size-sm);
  font-weight: 600;
}

.list {
  margin: 0;
  padding: 0;
  list-style: none;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
}

.item + .item {
  border-top: 1px solid var(--vr-color-border);
}

.row {
  padding: var(--vr-space-2) var(--vr-space-3);
}

.main {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.head,
.tags {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-1);
}

.name {
  margin-right: var(--vr-space-1);
  font-weight: 600;
}

.muted {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

.mono {
  font-family: var(--vr-font-mono);
}

.chevron[data-open='true'] {
  transform: rotate(90deg);
}

.facts {
  display: flex;
  flex-direction: column;
  gap: var(--vr-space-2);
  padding: var(--vr-space-3) var(--vr-space-3) var(--vr-space-3) var(--vr-space-8);
  border-top: 1px solid var(--vr-color-border);
}

dl {
  display: grid;
  grid-template-columns: 6rem minmax(0, 1fr);
  gap: var(--vr-space-2) var(--vr-space-3);
  margin: 0;
}

dt {
  font-size: var(--vr-font-size-xs);
  color: var(--vr-color-text-muted);
}

dd {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-1);
  margin: 0;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--vr-space-2);
}
</style>
