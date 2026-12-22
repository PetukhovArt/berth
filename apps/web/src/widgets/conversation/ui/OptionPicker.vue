<script setup lang="ts">
import families from '../../../shared/lib/model-catalog/families.json';
import { computed, shallowRef, useTemplateRef } from 'vue';
import { Check, ChevronDown } from '../../../shared/ui/icons';
import { VButton, VListbox, VTag, useIsPhone, vTooltip } from '../../../shared/ui/kit';
import ChatToolsOverlay from './ChatToolsOverlay.vue';
import { t } from '../../../shared/lib/i18n/i18n';
import type { PlainKey } from '../../../shared/lib/i18n/translate';
import type { AcpConfigOption } from '../../../entities/session';

const props = defineProps<{ option: AcpConfigOption; kind: 'model' | 'effort' | 'mode'; phone?: boolean }>();
const emit = defineEmits<{ pick: [id: string, value: string] }>();
const isPhone = useIsPhone();

const MODE_NAMES: Readonly<Record<string, PlainKey>> = {
  default: 'chat.mode.default',
  acceptEdits: 'chat.mode.acceptEdits',
  plan: 'chat.mode.plan',
  bypassPermissions: 'chat.mode.bypassPermissions',
  auto: 'chat.mode.auto',
};
const MODE_SEVERITY: Readonly<Record<string, 'info' | 'danger'>> = { plan: 'info', bypassPermissions: 'danger' };

type ModelTier = 'max' | 'pro' | 'balanced' | 'fast';
const TIER_SEVERITY: Readonly<Record<ModelTier, 'warn' | 'info' | 'secondary' | 'success'>> = {
  max: 'warn',
  pro: 'info',
  balanced: 'secondary',
  fast: 'success',
};

function tierOf(value: string, label: string, description?: string | null): ModelTier | null {
  const source = value === 'default' ? description ?? label : `${value} ${label}`;
  const words = source.toLowerCase().split(/[^a-z0-9]+/);
  if (words.includes('orchestrator')) return null;
  const key = words.find((word): word is keyof typeof families => Object.hasOwn(families, word));
  if (key) return families[key].tier as ModelTier;
  if (words.includes('grok')) return words.includes('heavy') ? 'max' : words.includes('fast') ? 'fast' : 'pro';
  return null;
}

const trigger = useTemplateRef<{ $el: HTMLElement }>('trigger');
const popover = useTemplateRef<InstanceType<typeof ChatToolsOverlay>>('popover');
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
const full = computed(() => nameOf(props.option.current, selected.value?.name ?? (props.option.current || props.option.name)));
const unavailable = computed(() => props.option.choices.length === 0);
const expanded = shallowRef(false);
const current = computed(() => props.option.current === 'default' && defaultModelName.value ? defaultModelName.value : short(full.value));
const EFFORT_SHORT: Readonly<Record<string, PlainKey>> = {
  low: 'chat.quick.effortShort.low',
  medium: 'chat.quick.effortShort.medium',
  high: 'chat.quick.effortShort.high',
  xhigh: 'chat.quick.effortShort.extraHigh',
  max: 'chat.quick.effortShort.max',
};
const narrowLabel = computed(() => {
  if (!props.phone) return current.value;
  if (props.kind === 'model') {
    return current.value.match(/^(?:Gemini|Claude)(?:\s+\d+(?:\.\d+)?)?\s+([\p{L}\d-]+)/iu)?.[1]
      ?? current.value.match(/^GPT-[\d.]+-([\p{L}\d-]+)/iu)?.[1] ?? current.value;
  }
  if (props.kind === 'effort') {
    const key = EFFORT_SHORT[props.option.current.toLowerCase()];
    if (key) return t(key);
  }
  return current.value;
});
const severity = computed(() => (props.kind === 'mode' ? (MODE_SEVERITY[props.option.current] ?? 'secondary') : 'secondary'));
const title = computed(() => {
  const name = props.kind === 'mode' ? `${t('chat.mode.title')} · ${full.value}`
    : props.option.current === 'default' && defaultModelName.value ? `${props.option.name} · ${defaultModelName.value} · ${full.value}`
    : `${props.option.name} · ${full.value}`;
  if (unavailable.value) return [name, t('chat.quick.optionsPending')].join(' · ');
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
  <VButton ref="trigger" v-tooltip="title" type="button" :aria-label="title" :aria-disabled="unavailable || undefined" :aria-expanded="expanded" class="picker" :class="[`picker-${kind}`, { 'vr-picker-trigger': kind === 'mode', loud: severity !== 'secondary' }]" text :severity="severity" size="small" aria-haspopup="dialog" :data-testid="`chat-${kind}`" :data-value="kind === 'mode' ? option.current : undefined"
    @touchstart="isPhone && $event.preventDefault()" @touchend="isPhone && !unavailable && popover?.toggle($event)"
    @mousedown="isPhone && $event.preventDefault()" @click="!unavailable && popover?.toggle($event)">
    <span class="picker-label" :data-has-narrow="phone && narrowLabel !== current || undefined">{{ current }}</span>
    <span v-if="phone && narrowLabel !== current" aria-hidden="true" class="picker-label picker-label-narrow">{{ narrowLabel }}</span>
    <ChevronDown :size="12" class="picker-chevron" aria-hidden="true" />
  </VButton>
  <ChatToolsOverlay ref="popover" picker :label="option.name" @show="expanded = true" @hide="expanded = false">
      <VListbox flat focus-on-open :filter="isPhone || kind === 'model' ? false : undefined" :model-value="option.current" :options="choices" :label="kind === 'mode' ? t('chat.mode.title') : option.name" :test-id="`chat-${kind}-choice`" @update:model-value="pick">
        <template #option="{ option: choice }">
          <Check v-if="isPhone && kind !== 'mode'" class="choice-check" :class="{ selected: choice.value === option.current }" :size="18" aria-hidden="true" />
          <span v-if="kind === 'model' && (choice.description || choice.tierLabel)" class="choice-row" :class="{ 'choice-row-phone': phone }">
            <span class="choice-with-desc">
              <span class="choice-label">{{ choice.label }}</span>
              <span v-if="choice.description" v-tooltip="choice.description" class="choice-desc">{{ choice.description }}</span>
            </span>
            <VTag v-if="choice.tierLabel" class="choice-tier" :value="choice.tierLabel" :severity="choice.tierSeverity" />
          </span>
          <span v-else :class="{ 'choice-label-phone': phone }" v-tooltip="choice.description ?? undefined">{{ choice.label }}</span>
        </template>
      </VListbox>
  </ChatToolsOverlay>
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

.picker-label {
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
}

.picker-mode .picker-label {
  white-space: normal;
  overflow-wrap: anywhere;
}

.picker-chevron {
  flex: none;
}

.picker-label-narrow { display: none; }

@container voice-composer (340px <= width < 400px) {
  :root[data-vr-viewport='phone'] .picker-effort .picker-label[data-has-narrow] { display: none; }
  :root[data-vr-viewport='phone'] .picker-effort .picker-label-narrow { display: inline; }
}

@container voice-composer (width < 340px) {
  .picker-label[data-has-narrow] { display: none; }
  .picker-label-narrow { display: inline; }
  .picker-mode {
    padding-inline: var(--vr-space-1);
  }

  .picker-mode .picker-chevron {
    display: none;
  }
}

.choice-check {
  flex: none;
  visibility: hidden;
}

.choice-check.selected {
  visibility: visible;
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

.choice-row-phone .choice-label, .choice-label-phone {
  white-space: normal;
  overflow-wrap: anywhere;
}
.choice-desc {
  overflow: hidden;
  font-size: var(--vr-font-size-xs);
  font-weight: 400;
  color: var(--vr-color-text-muted);
  text-overflow: ellipsis;
}
</style>
