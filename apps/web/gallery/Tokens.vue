<script setup>
import { computed } from 'vue';
import { tokens } from 'virtual:catalog';

const props = defineProps({ search: String });
const families = [
  ['Цвета', /^--vr-(color|status|tint|diff)-/],
  ['Палитра', /^--vr-palette-/],
  ['Отступы', /^--vr-space-/],
  ['Радиусы', /^--vr-radius-/],
  ['Размеры', /^--vr-size-/],
  ['Типографика', /^--vr-font-(size|leading)-/],
  ['Тени', /^--vr-shadow-/],
  ['Терминал', /^--vr-term-/],
];
const visible = computed(() => families.map(([title, re]) => ({
  title,
  names: tokens.names.filter(name => re.test(name) && name.includes(props.search.trim())),
})).filter(f => f.names.length));
const sizes = Object.entries(tokens.iconSizes).sort((a, b) => +a[0] - +b[0]);
const scale = new Set(['12', '14', '16', '20']);
</script>

<template>
  <section class="tokens">
    <p>Значения берутся из сгенерированных CSS-переменных ui-tokens и меняются вместе с темой. Число справа показывает, сколько раз токен встречается в файлах Vue. Нулевые токены стоит проверить перед удалением, они могут использоваться в ui-kit.</p>
    <section v-for="family in visible" :key="family.title">
      <h3>{{ family.title }} <small>{{ family.names.length }}</small></h3>
      <div class="grid" :data-family="family.title">
        <div v-for="name in family.names" :key="name" class="token" :data-unused="!tokens.usage[name] || undefined">
          <span v-if="/color|status|tint|diff|palette|term/.test(name)" class="swatch" :style="{ background: `var(${name})` }" />
          <span v-else-if="/space|size-(row|control|touch|icon|avatar)/.test(name)" class="bar" :style="{ width: `var(${name})` }" />
          <span v-else-if="/radius/.test(name)" class="radius" :style="{ borderRadius: `var(${name})` }" />
          <span v-else-if="/shadow/.test(name)" class="radius" :style="{ boxShadow: `var(${name})` }" />
          <span v-else-if="/font-size/.test(name)" class="type" :style="{ fontSize: `var(${name})` }">Берт Ag</span>
          <code>{{ name.slice(5) }}</code>
          <small>{{ tokens.usage[name] }}</small>
        </div>
      </div>
    </section>
    <section>
      <h3>Размеры иконок в шаблонах <small>{{ sizes.length }}</small></h3>
      <p>Оранжевым отмечены размеры вне предлагаемой шкалы 12, 14, 16 и 20 px.</p>
      <div class="grid">
        <div v-for="[size, count] in sizes" :key="size" class="token" :data-tone="scale.has(size) ? 'used' : 'copy'">
          <span class="icon" :style="{ width: size + 'px', height: size + 'px' }" />
          <code>{{ size }} px</code><small>{{ count }}</small>
        </div>
      </div>
    </section>
  </section>
</template>

<style scoped>
.tokens { padding:0 16px 24px }
h3 { margin:20px 0 8px; font-size:var(--vr-font-size-lg) }
small { color:var(--vr-color-text-muted); font-weight:500 }
.grid { display:grid; grid-template-columns:repeat(auto-fill,minmax(230px,1fr)); gap:6px }
.token { display:flex; align-items:center; gap:8px; min-width:0; padding:6px 8px; border:1px solid var(--vr-color-border); border-left:4px solid var(--tone, var(--vr-color-border)); border-radius:8px; background:var(--vr-color-surface) }
.token[data-unused] { opacity:.6; border-style:dashed }
.token code { flex:1; min-width:0; overflow-wrap:anywhere; font-size:var(--vr-font-size-xs) }
.swatch,.radius { flex:none; width:28px; height:28px; border:1px solid var(--vr-color-border) }
.swatch { border-radius:6px }
.radius { background:var(--vr-color-surface-muted) }
.bar { flex:none; max-width:60px; height:10px; background:var(--vr-color-accent); border-radius:2px }
.type { flex:none; color:var(--vr-color-text) }
.icon { flex:none; border:1.5px solid currentColor; border-radius:3px }
</style>
