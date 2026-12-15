<script setup lang="ts">
import { useTemplateRef } from 'vue';

const root = useTemplateRef<HTMLElement>('root');

function navigate(event: KeyboardEvent) {
  const list = root.value;
  const target = event.target;
  const key = event.key;
  if (!list || !(target instanceof HTMLElement) || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  if (target.closest('[data-vr-row-list]') !== list) return;
  const direction = key === 'ArrowDown' ? 1 : key === 'ArrowUp' ? -1 : 0;
  if (!direction && key !== 'Home' && key !== 'End') return;
  const rows = [...list.querySelectorAll<HTMLButtonElement>('.row-button:not(:disabled)')].filter(
    (row) => row.closest('[data-vr-row-list]') === list && row.getClientRects().length > 0,
  );
  if (!rows.length) return;
  const index = rows.findIndex((row) => row.contains(target));
  const fromSearch = target instanceof HTMLInputElement && (target.type === 'text' || target.type === 'search');
  if (index < 0 && !(fromSearch && direction)) return;
  const next = index < 0
    ? direction > 0 ? 0 : rows.length - 1
    : key === 'Home' ? 0 : key === 'End' ? rows.length - 1 : Math.max(0, Math.min(rows.length - 1, index + direction));
  event.preventDefault();
  rows[next]?.focus();
}
</script>

<template>
  <div ref="root" data-vr-row-list @keydown="navigate"><slot /></div>
</template>
