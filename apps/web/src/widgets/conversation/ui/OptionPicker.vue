<script setup lang="ts">
import { computed, useTemplateRef } from 'vue';
import { ChevronDown } from '../../../shared/ui/icons';
import { VButton, VListbox, VPopover, vTooltip } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import type { AcpConfigOption } from '../../../entities/session';

const props = defineProps<{ option: AcpConfigOption; kind: 'model' | 'effort' | 'mode' }>();
const emit = defineEmits<{ pick: [id: string, value: string] }>();

const MODE_NAMES: Readonly<Record<string, PlainKey>> = {
  default: 'chat.mode.default',
  acceptEdits: 'chat.mode.acceptEdits',
  plan: 'chat.mode.plan',
  bypassPermissions: 'chat.mode.bypassPermissions',
  auto: 'chat.mode.auto',
};
const MODE_SEVERITY: Readonly<Record<string, 'info' | 'danger'>> = { plan: 'info', bypassPermissions: 'danger' };

const trigger = useTemplateRef<{ $el: HTMLElement }>('trigger');
const popover = useTemplateRef<InstanceType<typeof VPopover>>('popover');
defineExpose({ open: () => trigger.value?.$el.click() });
const nameOf = (value: string, name: string) => {
  const key = props.kind === 'mode' ? MODE_NAMES[value] : undefined;
  return key ? t(key) : name;
};
const short = (name: string) => (props.kind === 'model' ? name.replace(/\s*\([^()]*\)$/, '') || name : name);
const full = computed(() => nameOf(props.option.current, props.option.choices.find((choice) => choice.value === props.option.current)?.name ?? props.option.current));
const current = computed(() => short(full.value));
const severity = computed(() => (props.kind === 'mode' ? (MODE_SEVERITY[props.option.current] ?? 'secondary') : 'secondary'));
const title = computed(() => {
  const name = props.kind === 'mode' ? t('chat.mode.title') : current.value === full.value ? props.option.name : `${props.option.name} · ${full.value}`;
  if (props.option.applies === 'next_start') return `${name} · ${t('chat.option.applyOnRestart')}`;
  return props.kind === 'mode' ? `${name} · ${t('chat.mode.cycle')}` : name;
});

const choices = computed(() => props.option.choices.map((choice) => ({ value: choice.value, label: nameOf(choice.value, choice.name), description: choice.description })));

function pick(value: unknown) {
  popover.value?.hide();
  if (typeof value === 'string' && value !== props.option.current) emit('pick', props.option.id, value);
}
</script>

<template>
  <VButton ref="trigger" v-tooltip="title" class="picker" :class="[`picker-${kind}`, { loud: severity !== 'secondary' }]" :label="current" icon-pos="right" text :severity="severity" size="small" aria-haspopup="listbox" :data-testid="`chat-${kind}`" :data-value="kind === 'mode' ? option.current : undefined" @click="popover?.toggle($event)">
    <template #icon><ChevronDown :size="12" /></template>
  </VButton>
  <VPopover ref="popover">
    <div class="list">
      <VListbox flat :model-value="option.current" :options="choices" :label="kind === 'mode' ? t('chat.mode.title') : option.name" :test-id="`chat-${kind}-choice`" @update:model-value="pick">
        <template #option="{ option: choice }">
          <span v-if="kind === 'model' && choice.description" class="choice-with-desc">
            <span class="choice-label">{{ choice.label }}</span>
            <span class="choice-desc">{{ choice.description }}</span>
          </span>
          <span v-else v-tooltip="choice.description ?? undefined">{{ choice.label }}</span>
        </template>
      </VListbox>
    </div>
  </VPopover>
</template>

<style scoped>
.picker {
  flex: none;
  min-width: 0;
  max-width: 100%;
  white-space: nowrap;
  height: 26px;
  padding: 0 var(--vr-space-2);
  border-radius: var(--vr-radius-control);
}

.loud {
  font-weight: 600;
}

.list {
  min-width: 180px;
  max-width: 320px;
}

.choice-with-desc {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
  padding: var(--vr-space-1) 0;
}

.choice-label {
  overflow: hidden;
  text-overflow: ellipsis;
}

.choice-desc {
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  color: var(--vr-color-text-muted);
  text-overflow: ellipsis;
}
</style>
