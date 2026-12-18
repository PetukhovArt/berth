<script setup lang="ts">
import '@vue-flow/core/dist/style.css';
import { computed, ref, watch } from 'vue';
import { MarkerType, Position, VueFlow } from '@vue-flow/core';
import { useBerth } from '../../../entities/session';
import { t } from '../../../shared/lib/i18n/i18n';
import { VButton, VSelect } from '../../../shared/ui/kit';
import { acceptReport, previewProject, publish, retry, start, steps, type Route, type Step } from '../model/preview';

const berth = useBerth();
const registered = computed(() => Array.from(berth?.entities.value.projects.values() ?? [], ({ id, name }) => ({ id, name })));
const projects = computed(() => registered.value.length ? registered.value : [{ id: 'demo-frontend', name: 'frontend' }, { id: 'demo-berth', name: 'berth' }]);
const selected = ref('');
watch(projects, list => { if (list[0] && !list.some(p => p.id === selected.value)) selected.value = list[0].id; }, { immediate: true });
const project = computed(() => previewProject(selected.value));
const tab = ref<'settings' | 'graph' | 'work' | 'journal'>('settings');
const tabs = ['settings', 'graph', 'work', 'journal'] as const;
const step = ref<Step>('plan');
const edit = computed(() => project.value.draft.assignments[step.value]);
const order = computed(() => steps(project.value.draft));
const routes: Route[] = ['codex', 'remote', 'cloud'];
const targets = computed(() => routes.map(id => ({ id, name: t(`factory.preview.${id}`) })));
const locked = computed(() => ['plan', 'review', 'cross'].includes(step.value));
const dirty = computed(() => JSON.stringify(project.value.draft) !== JSON.stringify(project.value.live));
const conflict = computed(() => {
  const { cross, assignments } = project.value.draft;
  return cross && (assignments.cross.route === 'cloud') === (assignments.implement.route === 'cloud');
});
const run = computed(() => project.value.run);
const last = computed(() => run.value?.history.at(-1));
const expired = computed(() => run.value?.history.find(a => a.status === 'expired'));
watch(order, ids => { if (!ids.includes(step.value)) step.value = 'plan'; });
const nodes = computed(() => [...order.value, 'human' as const].map((id, i) => ({
  id, label: t(`factory.preview.${id}`), class: id === step.value ? 'picked' : '',
  position: { x: (Math.floor(i / 3) % 2 ? 2 - i % 3 : i % 3) * 210, y: Math.floor(i / 3) * 96 },
  sourcePosition: i % 3 === 2 ? Position.Bottom : Math.floor(i / 3) % 2 ? Position.Left : Position.Right,
  targetPosition: i % 3 === 0 ? Position.Top : Math.floor(i / 3) % 2 ? Position.Right : Position.Left,
})));
const edges = computed(() => nodes.value.flatMap((source, i) => {
  const target = nodes.value[i + 1];
  return target ? [{ id: source.id + '-' + target.id, source: source.id, target: target.id, markerEnd: MarkerType.ArrowClosed, type: 'straight' }] : [];
}));
function choose(id: string) {
  const found = order.value.find(item => item === id);
  if (found) step.value = found;
}
</script>

<template>
  <section class="preview" data-testid="factory-preview">
    <header>
      <div><h2>{{ t('factory.preview.title') }}</h2><p>{{ t('factory.preview.intro') }}</p></div>
      <label>{{ registered.length ? t('factory.preview.projects') : t('factory.preview.sample') }}
        <VSelect v-model="selected" :options="projects" option-label="name" option-value="id" data-testid="preview-project" />
      </label>
    </header>
    <div class="summary"><span>{{ t('factory.preview.blueprint') }}</span><strong>{{ t('factory.preview.version', { n: project.version }) }}</strong></div>
    <nav><VButton v-for="name in tabs" :key="name" :label="t(`factory.preview.${name}`)" :severity="name === tab ? 'primary' : 'secondary'" :aria-pressed="name === tab" :data-testid="'preview-' + name" @click="tab = name" /></nav>
    <section v-if="tab === 'settings'" class="card">
      <h3>{{ t('factory.preview.settings') }} · {{ t(project.enabled ? 'factory.preview.on' : 'factory.preview.off') }}</h3>
      <p>{{ t('factory.preview.policy') }}</p>
      <VButton :label="t(project.enabled ? 'factory.preview.disable' : 'factory.preview.enable')" data-testid="preview-toggle" @click="project.enabled = !project.enabled" />
    </section>
    <section v-else-if="tab === 'graph'" class="card">
      <h3>{{ t('factory.preview.graph') }} · Lite</h3><p>{{ t('factory.preview.flowHint') }}</p>
      <VueFlow :key="selected + order.length" class="graph" :nodes="nodes" :edges="edges" fit-view-on-init :nodes-connectable="false" :nodes-draggable="false" :max-zoom="1.25" @node-click="choose($event.node.id)" />
      <div class="fields">
        <label>{{ t('factory.preview.edit') }}<VSelect v-model="step" :options="order.map(id => ({ id, name: t(`factory.preview.${id}`) }))" option-label="name" option-value="id" data-testid="preview-step" /></label>
        <label>{{ t('factory.preview.router') }}<VSelect v-model="edit.route" :options="targets" option-label="name" option-value="id" data-testid="preview-route" /></label>
        <label>Effort<VSelect v-model="edit.effort" :disabled="locked" :options="['medium', 'high']" data-testid="preview-effort" /></label>
      </div>
      <p>{{ t('factory.preview.tier') }} · {{ ['plan', 'implement'].includes(step) ? 'Pro' : 'Balanced' }}. {{ locked ? t('factory.preview.locked') : '' }}</p>
      <div class="actions"><VButton severity="secondary" :label="t(project.draft.cross ? 'factory.preview.remove' : 'factory.preview.add')" data-testid="preview-cross" @click="project.draft.cross = !project.draft.cross" />
        <VButton :disabled="!dirty || conflict" :label="t('factory.preview.publish')" data-testid="preview-publish" @click="publish(project)" /></div>
      <p role="status">{{ conflict ? t('factory.preview.routeMismatch') : t(dirty ? 'factory.preview.draft' : 'factory.preview.clean') }}</p>
    </section>
    <section v-else class="card">
      <h3>{{ t(tab === 'work' ? 'factory.preview.work' : 'factory.preview.log') }}</h3>
      <p v-if="!run">{{ t('factory.preview.nothing') }}</p>
      <template v-if="run && last">
        <strong>{{ t('factory.preview.run', { n: run.version }) }}</strong>
        <p v-if="tab === 'journal'">{{ t('factory.preview.why') }} {{ t(`factory.preview.${last.step}`) }} · {{ t(`factory.preview.${last.status}`) }}. {{ t('factory.preview.receipt') }}</p>
        <template v-else>
          <p role="status">{{ run.done ? t('factory.preview.done') : last.status === 'expired' ? t('factory.preview.waiting') : t(`factory.preview.${last.step}`) + ' · ' + t(`factory.preview.${last.route}`) + ' / ' + last.effort }}</p>
          <div class="actions" v-if="!run.done">
            <VButton v-if="last.status === 'running'" :label="t('factory.preview.accept')" data-testid="preview-accept" @click="acceptReport(run, last)" />
            <VButton v-if="last.status === 'running'" severity="secondary" :label="t('factory.preview.expire')" data-testid="preview-expire" @click="last.status = 'expired'" />
            <VButton v-else :label="t('factory.preview.retry')" data-testid="preview-retry" @click="retry(run)" />
            <VButton v-if="expired" severity="secondary" :label="t('factory.preview.late')" data-testid="preview-late" @click="acceptReport(run, expired)" />
          </div>
          <p v-if="run.stale" role="status">{{ t('factory.preview.ignored') }}</p>
        </template>
        <h4>{{ t('factory.preview.history') }}</h4>
        <ol><li v-for="a in run.history" :key="a.step + a.number">{{ t(`factory.preview.${a.step}`) }} #{{ a.number }} · {{ t(`factory.preview.${a.route}`) }} / {{ a.effort }} · {{ t(`factory.preview.${a.status}`) }}</li></ol>
      </template>
      <template v-if="tab === 'work' && (!run || run.done)">
        <VButton :disabled="!project.enabled" :label="t('factory.preview.start')" data-testid="preview-start" @click="start(project)" />
        <p v-if="!project.enabled">{{ t('factory.preview.disabled') }}</p>
      </template>
    </section>
  </section>
</template>

<style scoped>
.preview { box-sizing: border-box; padding: clamp(12px, 3vw, 36px); width: 100%; height: 100%; overflow: auto; color: var(--vr-color-text); background: var(--vr-color-canvas); }
header, .summary, .actions, nav, .fields { display: flex; flex-wrap: wrap; align-items: center; gap: var(--vr-space-3); }
header, .summary { justify-content: space-between; }
header, nav, .summary, .card { max-width: 62rem; margin-inline: auto; }
h2, h3 { margin: 0; }
h2 { font-size: 1.65em; }
p { color: var(--vr-color-text-muted); line-height: 1.5; }
label { display: grid; gap: var(--vr-space-1); font-size: var(--vr-font-size-sm); }
.summary { padding-block: var(--vr-space-3); border-block: 1px solid var(--vr-color-border); margin-block: var(--vr-space-4); }
.card { background: var(--vr-color-surface); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); margin-top: var(--vr-space-4); padding: var(--vr-space-4); }
.graph { height: 16rem; background: var(--vr-color-canvas); margin-block: var(--vr-space-3); }
.graph :deep(.vue-flow__node-default) { background: var(--vr-color-surface); color: var(--vr-color-text); border: 1px solid var(--vr-color-border); border-radius: var(--vr-radius-md); padding: 8px; width: 145px; text-align: center; }
.graph :deep(.vue-flow__node.picked) { border-color: var(--vr-status-running); }
.graph :deep(.vue-flow__edge-path) { stroke: var(--vr-color-text-muted); }
li { padding: .25em 0; }
</style>
