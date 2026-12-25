<script setup lang="ts">
import { useTemplateRef } from 'vue';
import { VTextarea } from './kit';

defineProps<{
  modelValue?: string;
  inputId?: string;
  placeholder?: string;
  ariaLabel?: string;
  rows?: number | string;
  autoResize?: boolean;
  autofocus?: boolean;
  readonly?: boolean;
  disabled?: boolean;
  enterkeyhint?: 'search' | 'enter' | 'done' | 'next' | 'previous' | 'send' | 'go';
  inputTestid?: string;
  variant?: 'composer' | 'modal';
  expanded?: boolean;
  hideControls?: boolean;
  skillHighlight?: boolean;
  inputAttrs?: Record<string, unknown>;
}>();

const emit = defineEmits<{
  'update:modelValue': [value: string];
  focus: [event: FocusEvent];
  input: [event: Event];
  click: [event: MouseEvent];
  keyup: [event: KeyboardEvent];
  select: [event: Event];
  scroll: [event: Event];
  compositionstart: [event: CompositionEvent];
  compositionend: [event: CompositionEvent];
  keydown: [event: KeyboardEvent];
  paste: [event: ClipboardEvent];
}>();

const root = useTemplateRef<HTMLElement>('root');
const textarea = useTemplateRef<{ $el: HTMLTextAreaElement }>('textarea');
defineExpose({
  get root(): HTMLElement | null {
    return root.value;
  },
  get $el(): HTMLTextAreaElement | undefined {
    return textarea.value?.$el;
  },
  focus: (options?: FocusOptions) => textarea.value?.$el.focus(options),
});
</script>

<template>
  <div ref="root" class="prompt-box" :data-variant="variant ?? 'composer'">
    <slot name="before" />
    <div v-show="!hideControls" class="prompt-controls" :data-expanded="expanded || undefined">
      <div class="prompt-field">
        <slot name="mirror" />
        <VTextarea
          :id="inputId"
          ref="textarea"
          :model-value="modelValue"
          :rows="rows ?? 1"
          :auto-resize="autoResize"
          :autofocus="autofocus"
          :readonly="readonly"
          :disabled="disabled"
          :enterkeyhint="enterkeyhint"
          :placeholder="placeholder"
          :aria-label="ariaLabel"
          :data-skill-highlight="skillHighlight || undefined"
          :data-testid="inputTestid"
          v-bind="inputAttrs"
          class="prompt-input"
          @update:model-value="(value: string | undefined) => emit('update:modelValue', value ?? '')"
          @focus="(event: FocusEvent) => emit('focus', event)"
          @input="(event: Event) => emit('input', event)"
          @click="(event: MouseEvent) => emit('click', event)"
          @keyup="(event: KeyboardEvent) => emit('keyup', event)"
          @select="(event: Event) => emit('select', event)"
          @scroll.passive="(event: Event) => emit('scroll', event)"
          @compositionstart="(event: CompositionEvent) => emit('compositionstart', event)"
          @compositionend="(event: CompositionEvent) => emit('compositionend', event)"
          @keydown="(event: KeyboardEvent) => emit('keydown', event)"
          @paste="(event: ClipboardEvent) => emit('paste', event)"
        />
        <slot name="overlay" />
      </div>
      <div v-if="$slots.footer" class="prompt-foot">
        <slot name="footer" />
      </div>
    </div>
    <slot name="after" />
  </div>
</template>

<style scoped>
.prompt-box {
  container: voice-composer / inline-size;
  position: relative;
  display: flex;
  flex-direction: column;
  min-width: 0;
  --vr-composer-foreground: var(--vr-theme-chat-text, var(--vr-color-text));
  --p-button-text-secondary-color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
  --p-button-text-secondary-hover-background: color-mix(in srgb, var(--vr-composer-foreground) 10%, transparent);
  --p-button-text-secondary-active-background: color-mix(in srgb, var(--vr-composer-foreground) 16%, transparent);
  background: var(--vr-theme-composer, var(--vr-color-surface));
  border: 1px solid var(--vr-theme-border, var(--vr-color-border-strong));
  border-radius: var(--vr-radius-2xl);
}

.prompt-box :is(.attach, .talk, .more):not(:disabled):is(:hover, :active) {
  --p-button-text-secondary-color: var(--vr-composer-foreground);
}

.prompt-box[data-variant='modal'] {
  border-radius: var(--vr-radius-xl);
}

.prompt-box:focus-within {
  border-color: var(--vr-theme-accent, var(--vr-color-focus));
}

.prompt-box :deep(textarea) {
  color: var(--vr-composer-foreground);
}

.prompt-box :deep(textarea::placeholder) {
  color: var(--vr-theme-muted-text, var(--vr-color-text-subtle));
}

.prompt-controls {
  display: contents;
}

.prompt-field {
  position: relative;
}

.prompt-input {
  display: block;
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  height: var(--chat-input-height, auto);
  min-height: calc(1lh + 2 * var(--vr-space-3));
  max-height: var(--chat-input-limit, 40vh);
  field-sizing: content;
  overflow-y: auto;
  padding: var(--vr-space-3) 14px;
  color: var(--vr-color-text);
  font: inherit;
  font-size: var(--vr-font-size-control);
  font-weight: 400;
  font-style: normal;
  letter-spacing: normal;
  word-spacing: 0;
  tab-size: 8;
  text-align: start;
  line-height: 1.57;
  white-space: pre-wrap;
  overflow-wrap: break-word;
  word-break: normal;
  resize: none;
  background: none;
  border: 0;
  border-radius: 0;
  box-shadow: none;
  outline: none;
}

.prompt-box[data-variant='modal'] .prompt-input {
  min-height: 64px;
  padding: var(--vr-space-2) 50px var(--vr-space-2) 12px;
  font-size: var(--vr-font-size-label);
  line-height: 1.5;
}

.prompt-box[data-variant='modal'] :deep(.strip[data-scope='new-session']) {
  margin-bottom: var(--vr-space-2);
}

.prompt-input[data-skill-highlight='true'] {
  position: relative;
  color: transparent;
  caret-color: var(--vr-color-text);
}

.prompt-input[data-skill-highlight='true']::selection {
  color: var(--vr-color-text);
  background: color-mix(in srgb, var(--vr-color-accent) 45%, transparent);
}

.prompt-foot {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  min-width: 0;
  padding: var(--vr-space-1) var(--vr-space-2) var(--vr-space-2) 10px;
}
</style>
