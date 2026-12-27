<script setup lang="ts">
import { computed } from 'vue';
import { openChannelFor } from '../../../entities/session';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { VButton } from '../../../shared/ui/kit';
import type { Blueprint } from '../model/blueprint';
import type { FactoryItem } from '../model/factory';

const props = defineProps<{ blueprint: Blueprint; items: FactoryItem[]; stateId: string | null; revision?: string; unavailable?: boolean }>();
const emit = defineEmits<{ select: [id: string] }>();
const { t, formatNumber, formatRelative } = useI18n();

function stateKey(id: string) {
  return id.toLowerCase().replace(/[^a-z0-9]/g, '_');
}

const rows = computed(() => props.items.map(item => {
  const otherVersion = Boolean(item.revision && props.revision && item.revision !== props.revision);
  const id = otherVersion ? undefined : props.blueprint.states.find(state => stateKey(state.id) === item.state)?.id;
  const stage = id && props.blueprint.stages.find(step => step.state === id);
  const limits = stage && item.moves ? stage.exits.flatMap(exit => exit.to && exit.rounds ? [{
    to: exit.to,
    count: item.moves?.[item.state]?.[stateKey(exit.to)] ?? 0,
    max: exit.rounds,
  }] : []) : [];
  return { item, id, otherVersion, limits };
}));
const here = computed(() => rows.value.filter(row => !props.stateId || row.id === props.stateId));
const elsewhere = computed(() => rows.value.filter(row => props.stateId && row.id !== props.stateId));
</script>

<template>
  <section class="live" data-testid="factory-live-panel">
    <strong v-if="stateId">{{ stateId }}</strong>
    <span v-if="!unavailable && !items.length">{{ t('factory.livePanel.empty') }}</span>
    <span v-else-if="!unavailable && !here.length">{{ t('factory.livePanel.noneHere') }}</span>
    <template v-for="({ item, id, otherVersion, limits }, i) in [...here, ...elsewhere]" :key="`${item.hub}/${item.key}`">
      <strong v-if="i === here.length">{{ t('factory.livePanel.other') }}</strong>
      <article data-testid="factory-live-item">
        <strong>{{ item.key }}</strong>
        <div class="state">
          <VButton v-if="id && id !== stateId" size="small" text :label="id" @click="emit('select', id)" />
          <span v-else-if="!id">{{ item.state }}</span>
          <span v-if="otherVersion">{{ t('factory.livePanel.previous') }} · {{ item.revision?.slice(0, 8) }}</span>
          <span v-if="item.waiting">{{ t('factory.waiting') }}</span>
          <span v-else-if="item.live_run">{{ t('factory.live') }}</span>
          <small>{{ formatRelative(item.updated_at, 'short') }}</small>
        </div>
        <span v-if="item.waiting_for">{{ item.waiting_for }}</span>
        <span v-for="(limit, index) in limits" :key="index">
          {{ t('factory.flow.moved') }} → {{ limit.to }} · {{ limit.count }} / {{ limit.max }}
        </span>
        <small v-for="(assignment, index) in item.assigned" :key="index">
          {{ t('factory.livePanel.assigned') }} · {{ [assignment.role, assignment.harness, assignment.model, assignment.machine].filter(Boolean).join(' · ') }}
        </small>
        <template v-if="item.latest">
          <span>{{ t('factory.livePanel.latest') }} · {{ [item.latest.stage, item.latest.role, item.latest.status].filter(Boolean).join(' · ') }}</span>
          <small v-if="item.latest.agent || item.latest.machine">{{ [item.latest.agent, item.latest.machine].filter(Boolean).join(' · ') }}</small>
          <small v-if="item.latest.tokens != null">{{ t('factory.tokens', { amount: formatNumber(item.latest.tokens) }) }}</small>
          <small v-if="item.latest.cost_usd != null">{{ t('factory.livePanel.estimate', {
            cost: formatNumber(item.latest.cost_usd, { style: 'currency', currency: 'USD', maximumFractionDigits: 6 }),
          }) }}</small>
        </template>
        <VButton size="small" severity="secondary" :label="t('factory.livePanel.channel')" data-testid="factory-live-channel" @click="openChannelFor(item.key)" />
      </article>
    </template>
  </section>
</template>

<style scoped>
.live, article { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--vr-space-2); overflow-wrap: anywhere; }
article { border-top: 1px solid var(--vr-color-border); padding-block: var(--vr-space-2); }
.state { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-2); }
small { color: var(--vr-color-text-muted); }
</style>
