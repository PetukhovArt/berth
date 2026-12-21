<script setup>
import { ref, computed, nextTick, useSlots, watch } from 'vue';
import { DARK_CLASS, useIsPhone } from '@ui/kit';
import catalog from 'virtual:catalog';
import Audit from './Audit.vue';
import Reuse from './Reuse.vue';
import { levels, marks, shared } from './reuse';
import Tokens from './Tokens.vue';

const review = ref(true);
const reviewSearch = ref('');
const reviewTop = ref(0);
const returning = ref(false);
function tone(item) {
  if (!item) return;
  if (marks.get(item)?.some(m => m.kind === 'copy')) return 'copy';
  return shared(item) ? 'base' : marks.has(item) ? 'used' : undefined;
}
function childTone(name) {
  const found = catalog.filter(c => c.name === name);
  if (found.length === 1) return tone(found[0]);
}
async function switchMode(next, name = '') {
  if (review.value) reviewTop.value = scroll.value.scrollTop;
  review.value = next;
  returning.value = !!name;
  trail.value = [];
  parent.value = null;
  search.value = name;
  layer.value = '';
  live.value = !name;
  await nextTick();
  scroll.value.scrollTop = next ? reviewTop.value : 0;
}

const slots = useSlots();
const search = ref('');
const layer = ref('');
const live = ref(true);
const dark = ref(false);
const phone = useIsPhone();
const scroll = ref();
const trail = ref([]);
const parent = ref(null);
function descendants(root) {
  const found = new Set();
  function visit(item) {
    if (found.has(item)) return;
    found.add(item);
    for (const child of catalog) {
      if (item.children.includes(child.name)) visit(child);
    }
  }
  visit(root);
  found.delete(root);
  return found;
}
const scope = computed(() => parent.value ? descendants(parent.value) : null);
function explore(name, root = null) {
  trail.value.push([search.value, layer.value, live.value, scroll.value.scrollTop, parent.value]);
  parent.value = root;
  search.value = name;
  layer.value = '';
  live.value = !!root;
  scroll.value.scrollTop = 0;
}
async function back() {
  const [query, group, examples, top, root] = trail.value.pop();
  parent.value = root;
  search.value = query;
  layer.value = group;
  live.value = examples;
  await nextTick();
  scroll.value.scrollTop = top;
}
watch(dark, value => document.documentElement.classList.toggle(DARK_CLASS, value));
const layers = levels;
function sample(c) {
  return c.name === 'PersonAvatar' && c.layer !== 'shared' ? null : slots[c.name];
}
const filtered = computed(() => catalog.filter(c =>
  (!scope.value || scope.value.has(c)) &&
  (!live.value || sample(c)) && (!layer.value || c.level === layer.value) &&
  (c.name + ' ' + c.path).toLowerCase().includes(search.value.trim().toLowerCase())));
</script>

<template>
  <div ref="scroll" class="catalog">
    <header>
      <button v-if="returning && !trail.length" @click="switchMode(true)">← К плану</button>
      <button v-else-if="!trail.length" @click="switchMode(!review)">{{ review ? 'Каталог →' : 'Переиспользование →' }}</button>
      <input v-if="review" v-model="reviewSearch" type="search" placeholder="Компонент или группа" aria-label="Поиск по группам" />
      <template v-else>
      <button v-if="trail.length" @click="back">← Назад</button>
      <strong v-if="parent">Внутри {{ parent.name }}</strong>
      <input v-model="search" type="search" placeholder="Имя или путь" aria-label="Поиск" />
      <select v-model="layer" aria-label="Уровень">
        <option value="">Все уровни</option>
        <option v-for="key in layers" :key="key">{{ key }}</option>
      </select>
      <label><input v-model="live" type="checkbox" /> Только примеры</label>
      </template>
      <label><input v-model="dark" type="checkbox" /> Тёмная тема</label>
      <b v-if="!review">{{ phone ? 'phone' : 'wide' }} · {{ filtered.length }} / {{ catalog.length }}</b>
      <div class="legend">
        <span data-tone="base">Общий UI</span>
        <span data-tone="copy">Повтор фрагмента</span>
        <span data-tone="used">Уже переиспользуется</span>
      </div>
    </header>
    <Reuse v-show="review" :search="reviewSearch" :has="name => !!slots[name]" @inspect="switchMode(false, $event)">
      <template #demo="{ component }"><slot :name="component" /></template>
    </Reuse>
    <template v-if="!review">
    <Audit />
    <Tokens v-if="layer === 'Tokens'" :search="search" />
    <main v-else>
      <article v-for="item in filtered" :key="item.path + item.name" :data-name="item.name" :data-tone="tone(item)">
        <div class="name"><strong>{{ item.name }}</strong><small>{{ item.level }} · {{ item.layer }}</small></div>
        <div v-if="shared(item)" data-tone="base" class="mark">Общий UI</div>
        <details v-for="mark in marks.get(item)" :key="mark.target" :data-tone="mark.kind" class="mark">
          <summary>{{ mark.kind === 'copy' ? 'Повтор →' : 'Использует' }} {{ mark.target }} × {{ mark.hits.length }}</summary>
          <pre v-for="hit in mark.hits" :key="hit.line">{{ item.name }}.vue:{{ hit.line }}
{{ hit.code }}</pre>
        </details>
        <div v-if="sample(item)" class="preview"><slot :name="item.name" /></div>
        <div v-else>
          <p>Без примера · {{ item.children.length ? 'Компоненты в шаблоне' : 'См. шаблон' }}</p>
          <button v-if="item.children.length" @click="explore('', item)"><strong>Показать все вложенные</strong></button>
          <button v-for="name in item.children" :key="name" :data-tone="childTone(name)" @click="explore(name)">{{ name }}</button>
        </div>
        <details>
          <summary>{{ item.path }}</summary>
          <p>Совпадения по тегу · {{ item.uses.length }}. Возможны одноимённые компоненты и пропуски при переименовании.</p>
          <div v-for="path in item.uses" :key="path">{{ path }}</div>
          <pre>{{ item.template }}</pre>
        </details>
      </article>
      <p v-if="!filtered.length">Нет совпадений. Снимите «Только примеры» или измените поиск.</p>
    </main>
    </template>
  </div>
</template>

<style scoped>
.catalog { height:100%; overflow:auto; overflow-wrap:anywhere; }
.catalog :deep([data-tone="base"]) { --tone:var(--vr-color-accent) }
.catalog :deep([data-tone="copy"]) { --tone:var(--vr-color-warn) }
.catalog :deep([data-tone="used"]) { --tone:var(--vr-color-success) }
.legend { display:flex; flex-wrap:wrap; gap:4px 14px; font-size:var(--vr-font-size-xs) }
.legend span,.mark { border-left:4px solid var(--tone); padding-left:7px }
.mark { margin-top:8px; font-size:var(--vr-font-size-sm) }
.mark summary { color:inherit }
.catalog article[data-tone],.catalog article > div:not(.preview) > button[data-tone] { border-color:var(--tone); border-left-width:4px }
:root[data-vr-viewport='phone'] header { position:static }
header,.name,.preview { display:flex; flex-wrap:wrap; align-items:center; gap:12px }
header { position:sticky; top:0; z-index:5; background:var(--vr-color-surface); border-bottom:1px solid var(--vr-color-border); padding:12px 16px }
header input,header select { accent-color:var(--vr-color-accent); font:inherit; }
header input[type=search],header select { min-width:0; color:inherit; background:var(--vr-color-page); border:1px solid var(--vr-color-border-control); padding:7px; border-radius:6px }
header b { margin-left:auto; }
header > button,article > div:not(.preview) > button { border:1px solid var(--vr-color-border); background:var(--vr-color-page); color:inherit; border-radius:6px; margin:0 4px 6px 0; padding:6px; font:inherit }
main { display:grid; grid-template-columns:repeat(auto-fit,minmax(min(100%,380px),1fr)); gap:14px; padding:14px; align-items:start; }
article { min-width:0; border-radius:12px; border:1px solid var(--vr-color-border); padding:16px; background:var(--vr-color-surface); }
.name { justify-content:space-between; font-size:var(--vr-font-size-lg); }
small,summary,p { color:var(--vr-color-text-muted); }
.preview { position:relative; min-height:72px; padding:16px 0; }
.preview > :slotted(*) { max-width:100%; }
details { font:var(--vr-font-size-xs)/1.6 var(--vr-font-family); }
summary { user-select:text; cursor:pointer; }
pre { max-height:350px; overflow:auto; background:var(--vr-color-page); padding:10px; white-space:pre-wrap; }
</style>
