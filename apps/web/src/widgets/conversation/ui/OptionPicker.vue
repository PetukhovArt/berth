<script setup lang="ts">
import { computed, useTemplateRef } from 'vue';
import { ChevronDown } from '../../../shared/ui/icons';
import { VButton, VListbox, VPickerPopover, VTag, vTooltip } from '../../../shared/ui/kit';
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

type ModelTier = 'deep' | 'flagship' | 'balanced' | 'fast';
const TIER_SEVERITY: Readonly<Record<ModelTier, 'warn' | 'info' | 'secondary' | 'success'>> = {
  deep: 'warn',
  flagship: 'info',
  balanced: 'secondary',
  fast: 'success',
};

function tierOf(value: string, label: string, description?: string | null): ModelTier | null {
  const hay = (value === 'default' && description ? description : `${value} ${label}`).toLowerCase();
  if (/\b(fable|orchestrator|terra|heavy)\b/.test(hay) || hay.includes('fable') || hay.includes('orchestrator') || hay.includes('terra')) return 'deep';
  if (/\b(haiku|luna|hydrogen|flash|mini|lite|spark|fast)\b/.test(hay) || hay.includes('haiku') || hay.includes('luna') || hay.includes('hydrogen')) return 'fast';
  if (/\b(opus|astra|neon|pro)\b/.test(hay) || hay.includes('opus') || hay.includes('astra') || hay.includes('neon') || /\bgrok-[34]\b/.test(hay)) return 'flagship';
  if (/\b(sonnet|sol|carbon)\b/.test(hay) || hay.includes('sonnet') || hay.includes('carbon') || /-sol\b/.test(hay)) return 'balanced';
  return null;
}

const trigger = useTemplateRef<{ $el: HTMLElement }>('trigger');
const popover = useTemplateRef<InstanceType<typeof VPickerPopover>>('popover');
defineExpose({ open: () => trigger.value?.$el.click() });
const nameOf = (value: string, name: string) => {
  const key = props.kind === 'mode' ? MODE_NAMES[value] : undefined;
  return key ? t(key) : name;
};
const short = (name: string) => (props.kind === 'model' ? name.replace(/\s*\([^()]*\)$/, '') || name : name);
const selected = computed(() => props.option.choices.find((choice) => choice.value === props.option.current));
const defaultModelName = computed(() => {
  if (props.kind !== 'model') return undefined;
  const defaultChoice = props.option.choices.find((choice) => choice.value === 'default');
  const advertised = defaultChoice?.description?.split(' · ', 1)[0]?.trim();
  return advertised && props.option.choices.find((choice) => choice.value !== 'default' && choice.name === advertised)?.name;
});
const full = computed(() => nameOf(props.option.current, selected.value?.name ?? props.option.current));
const current = computed(() => props.option.current === 'default' && defaultModelName.value ? defaultModelName.value : short(full.value));
const severity = computed(() => (props.kind === 'mode' ? (MODE_SEVERITY[props.option.current] ?? 'secondary') : 'secondary'));
const title = computed(() => {
  const name = props.kind === 'mode' ? t('chat.mode.title')
    : props.option.current === 'default' && defaultModelName.value ? `${props.option.name} · ${defaultModelName.value} · ${full.value}`
    : current.value === full.value ? props.option.name : `${props.option.name} · ${full.value}`;
  if (props.option.applies === 'next_start') return `${name} · ${t('chat.option.applyOnRestart')}`;
  return props.kind === 'mode' ? `${name} · ${t('chat.mode.cycle')}` : name;
});

const choices = computed(() =>
  props.option.choices.map((choice) => {
    const label = choice.value === 'default' && defaultModelName.value ? `${choice.name} · ${defaultModelName.value}` : nameOf(choice.value, choice.name);
    const tier = props.kind === 'model' ? tierOf(choice.value, label, choice.description) : null;
    return {
      value: choice.value,
      label,
      description: choice.description,
      tierLabel: tier ? t(`chat.modelTier.${tier}`) : null,
      tierSeverity: tier ? TIER_SEVERITY[tier] : undefined,
    };
  }),
);

function pick(value: unknown) {
  popover.value?.hide();
  if (typeof value === 'string' && value !== props.option.current) emit('pick', props.option.id, value);
}
</script>

<template>
  <VButton ref="trigger" v-tooltip="title" class="picker vr-picker-trigger" :class="[`picker-${kind}`, { loud: severity !== 'secondary' }]" :label="current" icon-pos="right" text :severity="severity" size="small" aria-haspopup="dialog" :data-testid="`chat-${kind}`" :data-value="kind === 'mode' ? option.current : undefined" @click="popover?.toggle($event)">
    <template #icon><ChevronDown :size="12" /></template>
  </VButton>
  <VPickerPopover ref="popover">
      <VListbox flat focus-on-open :model-value="option.current" :options="choices" :label="kind === 'mode' ? t('chat.mode.title') : option.name" :test-id="`chat-${kind}-choice`" @update:model-value="pick">
        <template #option="{ option: choice }">
          <span v-if="kind === 'model' && (choice.description || choice.tierLabel)" class="choice-row">
            <span class="choice-with-desc">
              <span class="choice-label">{{ choice.label }}</span>
              <span v-if="choice.description" v-tooltip="choice.description" class="choice-desc">{{ choice.description }}</span>
            </span>
            <VTag v-if="choice.tierLabel" class="choice-tier" :value="choice.tierLabel" :severity="choice.tierSeverity" />
          </span>
          <span v-else v-tooltip="choice.description ?? undefined">{{ choice.label }}</span>
        </template>
      </VListbox>
  </VPickerPopover>
</template>

<style scoped>
.picker {
  flex: none;
  min-width: 0;
  max-width: 100%;
  white-space: nowrap;
  padding: 0 var(--vr-space-2);
  border-radius: var(--vr-radius-control);
}

.loud {
  font-weight: 600;
}

.choice-row {
  display: flex;
  flex: 1;
  gap: var(--vr-space-3);
  align-items: center;
  justify-content: space-between;
  min-width: 0;
  padding: var(--vr-space-1) 0;
}

.choice-with-desc {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}

.choice-tier {
  flex: none;
  font-size: var(--vr-font-size-xs);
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
