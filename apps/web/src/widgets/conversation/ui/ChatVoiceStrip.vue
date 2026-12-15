<script setup lang="ts">
import { useTemplateRef } from 'vue';
import { t } from '../../../shared/lib/i18n/i18n';
import { Mic, Square, X } from '../../../shared/ui/icons';
import { VButton, VProgressBar, vTooltip } from '../../../shared/ui/kit';

defineProps<{
  mode: 'record' | 'live' | 'prepare';
  progress?: number | null;
  status: string;
  phase?: 'listen' | 'wait' | 'speak';
  elapsed?: string;
  listening?: boolean;
  muted?: boolean;
}>();
const emit = defineEmits<{ stop: []; discard: []; mute: [] }>();
const stop = useTemplateRef<{ $el: HTMLElement }>('stop');
defineExpose({ focusStop: () => stop.value?.$el.focus() });

const BARS = [4, 5, 9, 15, 11, 6, 4, 7, 17, 12, 8, 6, 4, 4, 7, 13, 19, 13, 7, 5, 4, 6, 10, 15, 8, 5, 3, 5, 4, 8, 15, 11, 6, 4, 10, 15, 10, 6, 4, 4];
</script>

<template>
  <div
    class="strip"
    :data-mode="mode"
    :data-phase="phase"
    :data-animated="mode === 'record' || listening || phase === 'speak' || undefined"
    :data-testid="mode === 'prepare' ? 'chat-voice-preparing' : mode === 'record' ? 'chat-recording' : 'chat-voice'"
    @keydown.esc.stop.prevent="emit('discard')"
  >
    <VButton
      v-if="mode === 'record'" v-tooltip="t('chat.discardRecording')" class="voice-key" severity="secondary" text size="small"
      :aria-label="t('chat.discardRecording')" data-testid="chat-record-discard" @click="emit('discard')"
    ><template #icon><X :size="14" /></template></VButton>
    <div class="state" role="status" :data-testid="mode === 'live' ? 'chat-voice-status' : undefined">
      <span class="dot" aria-hidden="true" />
      {{ status }}
    </div>
    <VProgressBar v-if="mode === 'prepare'" class="preparation-progress" :label="status" :value="progress" />
    <div v-else class="wave" aria-hidden="true">
      <span v-for="(height, i) in BARS" :key="i" :style="{ '--bar': i, '--h': height + 'px' }" />
    </div>
    <VButton
      v-if="mode === 'prepare'" :label="t('common.cancel')" size="small" severity="secondary" outlined
      data-testid="chat-voice-cancel-preparation" @click="emit('discard')"
    />
    <template v-else-if="mode === 'record'">
      <span class="elapsed" aria-hidden="true">{{ elapsed }}</span>
      <VButton
        ref="stop" v-tooltip="t('chat.finishRecording')" class="voice-key" severity="danger" text size="small"
        :aria-label="t('chat.finishRecording')" data-testid="chat-record-stop" @click="emit('stop')"
      ><template #icon><Square :size="12" fill="currentColor" /></template></VButton>
    </template>
    <template v-else>
      <VButton
        v-if="phase === 'speak'" v-tooltip="t('chat.stopReading')" class="voice-key" severity="secondary" text size="small"
        :aria-label="t('chat.stopReading')" data-testid="chat-voice-stop-reading" @click="emit('stop')"
      ><template #icon><Square :size="12" fill="currentColor" /></template></VButton>
      <VButton
        class="voice-key" severity="secondary" text size="small" :aria-pressed="muted"
        :aria-label="muted ? t('agents.sessionView.chatVoiceUnmute') : t('agents.sessionView.chatVoiceMute')"
        data-testid="chat-voice-mute" @click="emit('mute')"
      ><template #icon><Mic :size="14" /></template></VButton>
      <VButton
        class="voice-key" severity="danger" text size="small"
        :aria-label="t('agents.sessionView.chatVoiceEnd')" data-testid="chat-voice-end" @click="emit('discard')"
      ><template #icon><X :size="14" /></template></VButton>
    </template>
  </div>
</template>

<style scoped>
.strip {
  display: flex;
  align-items: center;
  min-width: 0;
  gap: var(--vr-space-2);
  padding: var(--vr-space-1);
  border: 1px solid var(--vr-theme-border, var(--vr-color-border-strong));
  border-radius: var(--vr-radius-lg);
  background: var(--vr-theme-composer, var(--vr-color-surface-muted));
  color: var(--vr-theme-muted-text, var(--vr-color-text-muted));
}

.strip[data-mode='record'] {
  margin: var(--vr-space-2) var(--vr-space-2) 0;
  border-radius: var(--vr-radius-2xl);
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
  overflow-wrap: anywhere;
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
  background: var(--voice-indicator);
  opacity: 0.55;
}

@media (prefers-reduced-motion: no-preference) {
  .strip[data-animated] .wave span {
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
  width: 28px;
  height: 28px;
}

.voice-key[aria-pressed='true'] {
  color: var(--vr-color-danger);
}
</style>
