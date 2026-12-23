<script setup lang="ts">
import { computed, useTemplateRef } from 'vue';
import { shortcutLabel } from '../../../shared/lib/commands/keymap';
import { t } from '../../../shared/lib/i18n/i18n';
import { ArrowUp, Mic, MicOff, Square, X } from '../../../shared/ui/icons';
import { VButton, VProgressBar, vTooltip, VIconButton } from '../../../shared/ui/kit';

const props = defineProps<{
  mode: 'record' | 'live' | 'prepare';
  scope?: string;
  progress?: number | null;
  status: string;
  phase?: 'listen' | 'wait' | 'speak';
  elapsed?: string;
  listening?: boolean;
  muted?: boolean;
  interim?: string;
  canSend?: boolean;
}>();
const modeLabel = computed(() => props.mode === 'record' ? t('chat.dictationBand') : t('chat.voiceBand'));
const dismissLabel = computed(() => props.mode === 'record' ? t('chat.discardRecording')
  : props.mode === 'live' ? t('agents.sessionView.chatVoiceEnd') : t('common.cancel'));
const muteLabel = computed(() => {
  const label = props.muted ? t('agents.sessionView.chatVoiceUnmute') : t('agents.sessionView.chatVoiceMute');
  const key = shortcutLabel('voice.mute');
  return key ? `${label} (${key})` : label;
});
const testId = (suffix: string) => `${props.scope ?? 'chat'}-${suffix}`;
const emit = defineEmits<{ stop: []; send: []; discard: []; mute: [] }>();
const stop = useTemplateRef<{ $el: HTMLElement }>('stop');
const dismiss = useTemplateRef<{ $el: HTMLElement }>('dismiss');
defineExpose({ focusStop: () => (stop.value ?? dismiss.value)?.$el.focus() });

const BARS = [4, 5, 9, 15, 11, 6, 4, 7, 17, 12, 8, 6, 4, 4, 7, 13, 19, 13, 7, 5, 4, 6, 10, 15, 8, 5, 3, 5, 4, 8, 15, 11, 6, 4, 10, 15, 10, 6, 4, 4];
</script>

<template>
  <div
    class="strip"
    :data-mode="mode"
    :data-scope="scope"
    :data-phase="phase"
    :data-animated="mode === 'record' || listening || phase === 'speak' || undefined"
    :data-testid="testId(mode === 'prepare' ? 'voice-preparing' : mode === 'record' ? 'recording' : 'voice')"
    @keydown.esc.stop.prevent="emit('discard')"
  >
    <VIconButton
      ref="dismiss" class="voice-key"
      :label="dismissLabel" :data-testid="testId(mode === 'record' ? 'record-discard' : mode === 'live' ? 'voice-end' : 'voice-cancel-preparation')"
      @click="emit('discard')"
    ><template #icon><X :size="14" /></template></VIconButton>
    <div class="state" role="status" :data-testid="mode === 'live' ? testId('voice-status') : undefined">
      <span class="dot" aria-hidden="true" />
      <span v-if="mode !== 'prepare'" class="mode">{{ modeLabel }}</span>
      <span class="status-text" :class="{ 'sr-only': mode === 'record' }">{{ status }}</span>
    </div>
    <VProgressBar v-if="mode === 'prepare'" class="preparation-progress" :label="status" :value="progress" />
    <div v-else class="wave" aria-hidden="true">
      <span v-for="(height, i) in BARS" :key="i" :style="{ '--bar': i, '--h': height + 'px' }" />
    </div>
    <template v-if="mode === 'record'">
      <span v-if="elapsed" class="elapsed" aria-hidden="true">{{ elapsed }}</span>
      <VButton
        ref="stop" v-tooltip="t('chat.finishRecording')" class="voice-key" severity="danger" text size="small"
        :aria-label="t('chat.finishRecording')" :data-testid="testId('record-stop')" @click="emit('stop')"
      ><template #icon><Square :size="12" fill="currentColor" /></template></VButton>
      <VButton
        v-if="canSend" v-tooltip="t('chat.sendRecording')" class="voice-key send-recorded" text size="small"
        :aria-label="t('chat.sendRecording')" :data-testid="testId('record-send')" @click="emit('send')"
      ><template #icon><ArrowUp :size="14" /></template></VButton>
    </template>
    <template v-else-if="mode === 'live'">
      <VIconButton
        v-if="phase === 'speak'" class="voice-key"
        :label="t('chat.stopReading')" :data-testid="testId('voice-stop-reading')" @click="emit('stop')"
      ><template #icon><Square :size="12" fill="currentColor" /></template></VIconButton>
      <VIconButton
        class="voice-key" :aria-pressed="muted"
        :label="muteLabel"
        :data-testid="testId('voice-mute')" @click="emit('mute')"
      ><template #icon><MicOff v-if="muted" :size="14" /><Mic v-else :size="14" /></template></VIconButton>
    </template>
  </div>
  <div v-if="interim && (mode !== 'live' || !muted)" class="interim" :class="{ 'vr-truncate': mode === 'live', 'interim-record': mode !== 'live' }" v-tooltip.top="mode === 'live' ? interim : undefined" :data-testid="testId('voice-interim')">{{ interim }}</div>
</template>

<style scoped>
.strip {
  display: flex;
  align-items: center;
  min-width: 0;
  min-height: 36px;
  margin: var(--vr-space-2) var(--vr-space-2) 0;
  gap: var(--vr-space-2);
  padding-inline: var(--vr-space-1);
  border-radius: var(--vr-radius-lg);
  background: color-mix(in srgb, var(--vr-theme-chat-text, var(--vr-color-text)) 6%, var(--vr-theme-composer, var(--vr-color-surface)));
  color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
}

:root[data-vr-viewport='phone'] .strip:not([data-scope]) {
  margin: 0;
  padding: 5px 6px;
  border-radius: var(--vr-radius-full);
  background: transparent;
}
:root[data-vr-viewport='phone'] .strip:not([data-scope]) .voice-key {
  padding: 0;
  width: var(--vr-size-touch);
  height: var(--vr-size-touch);
  border-radius: 50%;
  background: color-mix(in srgb, var(--vr-color-text) 9%, transparent);
}
:root[data-vr-viewport='phone'] .strip[data-mode='record']:not([data-scope]) .wave { visibility: visible; flex: 1; }
:root[data-vr-viewport='phone'] .strip[data-mode='record']:not([data-scope]) .mode { display: none; }
:root[data-vr-viewport='phone'] .strip[data-mode='record']:not([data-scope]) .voice-key:last-child {
  color: var(--vr-color-surface);
  background: var(--vr-color-text);
}

.strip[data-mode='record'] {
  --voice-indicator: var(--vr-color-danger);
}

.strip:is([data-mode='live'], [data-mode='prepare']) {
  --voice-indicator: var(--vr-theme-accent, var(--vr-color-focus));
}

.state {
  display: flex;
  align-items: center;
  min-width: 0;
  gap: var(--vr-space-1);
  font-size: var(--vr-font-size-label);
  overflow: hidden;
  white-space: nowrap;
}

.mode {
  color: var(--vr-theme-chat-text, var(--vr-color-text));
  flex: 0 0 auto;
  max-width: 100%;
  font-weight: 600;
}

.mode,
.status-text {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.interim {
  color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
}

.sr-only {
  position: absolute;
  width: 1px;
  height: 1px;
  clip-path: inset(50%);
}

.interim {
  margin: var(--vr-space-1) var(--vr-space-3) 0;
  font-size: var(--vr-font-size-label);
  font-style: italic;
}

.interim-record {
  margin: var(--vr-space-1) var(--vr-space-3) var(--vr-space-2);
  font-style: normal;
  color: var(--vr-theme-chat-text, var(--vr-color-text));
  line-height: 1.4;
  overflow-wrap: anywhere;
  max-height: 4.2em;
  overflow-y: auto;
}

.dot {
  flex: none;
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--voice-indicator);
}

.preparation-progress {
  flex: 1 1 48px;
  min-width: 32px;
}

.elapsed {
  flex: none;
  font: var(--vr-font-size-xs) var(--vr-font-mono);
  font-variant-numeric: tabular-nums;
}

.wave {
  display: flex;
  flex: 1 1 80px;
  align-items: center;
  justify-content: space-between;
  height: 24px;
  min-width: 12px;
  overflow: hidden;
  gap: 2px;
}

.wave span {
  flex: 1 0 1px;
  max-width: 3px;
  height: var(--h);
  border-radius: 2px;
  background: currentColor;
  opacity: 0.42;
}

@media (prefers-reduced-motion: no-preference) {
  :root:not(.vr-reduce-motion) .strip[data-animated] .wave span {
    animation: voice-wave calc(var(--vr-motion-slow) * 2) ease-in-out infinite alternate;
    animation-delay: calc(var(--bar) * var(--vr-motion-fast) * -0.15);
  }
}

@keyframes voice-wave {
  from { transform: scaleY(0.35); }
  to { transform: scaleY(1); }
}

.voice-key {
  flex: none;
  min-width: 32px;
  min-height: 32px;
}

@container voice-composer (max-width: 400px) {
  .wave {
    flex-basis: 0;
    min-width: 0;
    visibility: hidden;
  }

  .mode {
    flex: 0 1 auto;
  }

  .strip[data-mode='live'] .status-text {
    max-width: 110px;
  }
}

@media (pointer: coarse) {
  .voice-key,
  .strip[data-scope='new-session'] .voice-key.p-button {
    min-width: 44px;
    min-height: 44px;
  }
}

.voice-key[aria-pressed='true'] {
  color: var(--vr-color-danger);
}
</style>
