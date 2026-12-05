<script setup lang="ts">
import { Handle, Position } from '@vue-flow/core';
import { useI18n } from '../../../shared/lib/i18n/i18n';
import { Layers, UserRound } from '../../../shared/ui/icons';
import { VTag, vTooltip } from '../../../shared/ui/kit';
import { LINK_IN_Y, LINK_OUT_Y, type GroupNodeData } from '../lib/layout';

defineProps<{ data: GroupNodeData }>();
const { t } = useI18n();
</script>

<template>
  <section class="group" :class="{ proposed: data.group.proposed }" :style="{ width: `${data.width}px`, height: `${data.height}px` }" :data-group="data.group.id" data-testid="rule-group">
    <header class="head">
      <component :is="data.group.personal ? UserRound : Layers" :size="13" class="icon" />
      <span class="title">{{ data.group.personal ? t('rules.personal') : data.group.title }}</span>
      <VTag v-if="data.group.proposed" :value="t('rules.proposals.proposed')" severity="info" data-testid="rule-group-proposed" />
      <span v-else class="count">{{ t('rules.count', { count: data.group.rules.length }) }}</span>
    </header>
    <div class="projects">
      <template v-if="data.group.personal"><span class="note">{{ t('rules.onlyYou') }}</span></template>
      <template v-else>
        <span v-for="project in data.group.projects" :key="project" class="chip">{{ project }}</span>
        <span v-for="project in data.group.added" :key="`added:${project}`" v-tooltip="t('rules.proposals.projectAdded')" class="chip added" data-testid="rule-group-added">{{ project }}</span>
      </template>
    </div>
    <template v-if="!data.group.personal">
      <Handle id="right-out" type="source" :position="Position.Right" class="handle" :style="{ top: `${LINK_OUT_Y}px` }" :connectable="false" />
      <Handle id="left-in" type="target" :position="Position.Left" class="handle" :style="{ top: `${LINK_OUT_Y}px` }" :connectable="false" />
      <Handle id="left-out" type="source" :position="Position.Left" class="handle" :style="{ top: `${LINK_IN_Y}px` }" :connectable="false" />
      <Handle id="right-in" type="target" :position="Position.Right" class="handle" :style="{ top: `${LINK_IN_Y}px` }" :connectable="false" />
    </template>
  </section>
</template>

<style scoped>
.group {
  display: flex;
  flex-direction: column;
  gap: 6px;
  box-sizing: border-box;
  padding: 10px 14px;
  border: 1px solid var(--vr-color-border-strong);
  border-radius: var(--vr-radius-xl);
  background: var(--vr-color-surface);
  cursor: default;
}

.head {
  display: flex;
  align-items: center;
  gap: 7px;
  min-width: 0;
}

.icon {
  flex: none;
  color: var(--vr-color-text-muted);
}

.title {
  overflow: hidden;
  font-size: var(--vr-font-size-label);
  font-weight: 600;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.count,
.note {
  color: var(--vr-color-text-subtle);
  font-size: var(--vr-font-size-note);
  white-space: nowrap;
}

.projects {
  display: flex;
  align-items: center;
  gap: 5px;
  min-height: 20px;
  overflow: hidden;
}

.chip {
  display: inline-flex;
  align-items: center;
  height: 20px;
  padding: 0 7px;
  border-radius: var(--vr-radius-chip);
  background: var(--vr-color-chip-bg);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-note);
  white-space: nowrap;
}

.group.proposed {
  border: 1.5px dashed var(--vr-status-running);
  background: var(--vr-tint-running);
}

.chip.added {
  border: 1px dashed var(--vr-status-running);
  background: none;
  color: var(--vr-status-running);
}

.handle {
  opacity: 0;
  pointer-events: none;
}
</style>
