<script setup>
import { computed, ref } from 'vue';
import { groups, kinds, levels, statuses } from './reuse';

defineEmits(['inspect']);
const props = defineProps({ search: String, has: Function });
const level = ref('');
const kind = ref('');
const status = ref('');
const selected = computed(() => groups.filter(group => {
  const names = [group.title, group.target, group.base, ...group.rows.map(r => r.item.path)];
  return (!level.value || group.level === level.value) && (!kind.value || group.kind === +kind.value)
    && (!status.value || group.status === status.value)
    && names.join(' ').toLowerCase().includes(props.search.trim().toLowerCase());
}));
const total = computed(() => selected.value.reduce((sum, g) => sum + g.count, 0));
const files = group => group.rows.filter(r => r.kind === 'copy').length;
const demos = group => (group.demos ?? []).filter(name => props.has(name));
</script>

<template>
  <section class="review">
    <div class="tools">
      <h2>План оптимизации</h2>
      <select v-model="level" aria-label="Уровень">
        <option value="">Все уровни</option>
        <option v-for="name in levels" :key="name">{{ name }}</option>
      </select>
      <select v-model="kind" aria-label="Решение">
        <option value="">Все решения</option>
        <option v-for="(label, key) in kinds" :key="key" :value="key">{{ key }} · {{ label }}</option>
      </select>
      <select v-model="status" aria-label="Статус">
        <option value="">Все статусы</option>
        <option v-for="(label, key) in statuses" :key="key" :value="key">{{ label }}</option>
      </select>
    </div>
    <p>Группы идут в порядке работ, от токенов к экранам. Вхождения считаются при сборке по шаблону, стилю или скрипту. Раскройте строку, чтобы увидеть фрагмент, или перейдите в каталог.</p>
    <table>
      <thead><tr><th>#</th><th>Группа</th><th>Уровень</th><th>Решение</th><th>Повторы</th><th>Файлы</th><th>Статус</th></tr></thead>
      <tbody>
        <tr v-for="group in selected" :key="group.target">
          <td>{{ group.priority }}</td>
          <td><a :href="'#' + group.target">{{ group.title }}</a></td>
          <td>{{ group.level }}</td>
          <td>{{ group.kind }} · {{ kinds[group.kind] }}</td>
          <td :data-tone="group.count ? 'copy' : 'used'" class="num">{{ group.count }}</td>
          <td class="num">{{ files(group) }}</td>
          <td><span class="status" :data-status="group.status">{{ statuses[group.status] }}</span></td>
        </tr>
      </tbody>
      <tfoot><tr><td></td><td>Всего</td><td></td><td></td><td class="num">{{ total }}</td><td></td><td></td></tr></tfoot>
    </table>
    <p v-if="!selected.length">Нет совпадений. Проверьте поиск и фильтры.</p>
    <section v-for="group in selected" :id="group.target" :key="group.target" class="family">
      <h3>{{ group.priority }}. {{ group.title }}
        <small>{{ group.level }} · {{ kinds[group.kind] }} · Повторы {{ group.count }} в {{ files(group) }} файлах · Использования {{ group.usedCount }}</small>
        <span class="status" :data-status="group.status">{{ statuses[group.status] }}</span>
      </h3>
      <p>{{ group.reason }}</p>
      <div class="compare">
        <div class="base" :data-tone="group.kind === 5 ? undefined : 'base'">
          <small>{{ group.base ? 'Общая основа' : group.css ? 'Общее правило CSS' : 'Предложение' }}</small>
          <strong>{{ group.base || group.target }}</strong>
          <div v-if="group.base && group.target !== group.base" class="proposal">Предложение · {{ group.target }}</div>
          <code v-if="group.css">{{ group.css }}</code>
          <button v-else-if="group.base" @click="$emit('inspect', group.base)">В каталог →</button>
          <div v-for="name in demos(group)" :key="name" class="demo">
            <small>{{ name }}</small>
            <div class="stage"><slot name="demo" :component="name" /></div>
          </div>
        </div>
        <div class="rows">
          <details v-for="row in group.rows" :key="row.item.path + row.kind" :data-tone="row.kind">
            <summary><b>{{ row.item.name }}</b> · {{ row.kind === 'copy' ? 'Повтор' : 'Уже использует' }} × {{ row.hits.length }} <small>{{ row.item.level }}</small></summary>
            <button @click="$emit('inspect', row.item.name)">В каталог →</button>
            <div v-for="hit in row.hits" :key="hit.line">
              <code>{{ row.item.path }}:{{ hit.line }}</code>
              <pre>{{ hit.code }}</pre>
            </div>
          </details>
          <p v-if="!group.rows.length">Совпадений в исходниках нет.</p>
        </div>
      </div>
      <p><b>{{ group.status === 'keep' ? 'Решение' : 'План' }}</b> · {{ group.plan }}</p>
    </section>
    <p>Проверка каждой замены · светлая и тёмная темы, русский и английский, клавиатура и сенсорный ввод, ширины 360, 699, 700, 1024 и 1440 px. Локальные стили удаляются после проверки экрана.</p>
  </section>
</template>

<style scoped>
.review { max-width:1180px; margin:auto; padding:0 16px 36px }
.tools { display:flex; flex-wrap:wrap; align-items:center; gap:10px }
h2 { margin-right:auto }
h3 { margin:0; font-size:var(--vr-font-size-title); display:flex; flex-wrap:wrap; align-items:baseline; gap:4px 10px }
small { font-weight:500; color:var(--vr-color-text-muted) }
.family { border-top:1px solid var(--vr-color-border); margin:22px 0; padding-top:20px; scroll-margin-top:72px }
.compare { display:grid; grid-template-columns: minmax(0,2fr) minmax(0,3fr); gap:12px; align-items:start }
.base,details { border:1px solid var(--tone, var(--vr-color-border)); border-left-width:4px; background:var(--vr-color-surface); border-radius:9px; min-width:0 }
.base { padding:16px; container-type:inline-size }
.base strong { display:block; font-size:var(--vr-font-size-xl); margin:4px 0 }
.proposal { border-top:1px dashed var(--vr-color-border); padding-top:12px; margin:12px 0; font-weight:600 }
.demo { border-top:1px dashed var(--vr-color-border); margin-top:12px; padding-top:8px }
.stage { display:flex; flex-wrap:wrap; align-items:center; gap:10px; padding:10px 0; position:relative }
.rows { display:grid; gap:6px; min-width:0 }
summary { cursor:pointer; padding:10px 12px }
button { padding:6px 0; background:none; color:inherit; border:0; text-decoration:underline; font:inherit; cursor:pointer }
select { background:var(--vr-color-surface); color:inherit; border:1px solid var(--vr-color-border); border-radius:6px; padding:7px; font:inherit }
details[open] { padding:0 12px 10px }
details[open] summary { padding-inline:0 }
code,pre { display:block; font-size:var(--vr-font-size-xs); margin-top:8px }
pre { white-space:pre-wrap; background:var(--vr-color-page); padding:10px }
table { width:100%; border-collapse:collapse; font-size:var(--vr-font-size-sm); margin:8px 0 }
th,td { text-align:left; padding:6px 8px; border-bottom:1px solid var(--vr-color-border) }
th { color:var(--vr-color-text-muted); font-weight:600 }
td a { color:inherit }
.num { text-align:right; font-variant-numeric:tabular-nums }
td.num[data-tone] { border-left:4px solid var(--tone) }
tfoot td { font-weight:600 }
.status { font-size:var(--vr-font-size-xs); padding:1px 8px; border-radius:999px; border:1px solid var(--vr-color-border); font-weight:500 }
.status[data-status="done"] { border-color:var(--vr-color-success) }
.status[data-status="progress"] { border-color:var(--vr-color-warn) }
.status[data-status="keep"] { color:var(--vr-color-text-muted) }
:root[data-vr-viewport='phone'] .compare { grid-template-columns:minmax(0,1fr) }
:root[data-vr-viewport='phone'] h2 { width:100%; margin-bottom:0 }
:root[data-vr-viewport='phone'] table { display:block; overflow-x:auto }
</style>
