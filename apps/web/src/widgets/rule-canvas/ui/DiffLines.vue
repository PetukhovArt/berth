<script setup lang="ts">
import type { DiffLine } from '../../../entities/rule';

defineProps<{ lines: readonly DiffLine[]; testId: string }>();
</script>

<template>
  <pre class="diff" :data-testid="testId"><code><span v-for="(line, index) in lines" :key="index" class="line" :data-sign="line.sign === ' ' ? undefined : line.sign"><span class="sign">{{ line.sign }}</span>{{ line.text }}</span></code></pre>
</template>

<style scoped>
.diff {
  flex: none;
  max-height: 18rem;
  margin: 0;
  overflow: auto;
  padding: 6px 0;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  background: var(--vr-color-surface-sunken);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-note);
  line-height: 1.5;
}

.line {
  display: block;
  padding-right: var(--vr-space-2);
  white-space: pre;
}

.sign {
  display: inline-block;
  width: 1.8em;
  color: var(--vr-color-text-subtle);
  text-align: center;
  user-select: none;
}

.line[data-sign='+'] {
  background: color-mix(in srgb, var(--vr-color-success) 14%, transparent);
}

.line[data-sign='-'] {
  background: var(--vr-tint-crashed);
}

.line[data-sign='+'] .sign {
  color: var(--vr-color-success);
}

.line[data-sign='-'] .sign {
  color: var(--vr-status-crashed);
}
</style>
