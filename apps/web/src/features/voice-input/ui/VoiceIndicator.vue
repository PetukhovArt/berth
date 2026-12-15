<script setup lang="ts">
import { computed } from 'vue';
import { Mic } from '../../../shared/ui/icons';
import { VButton } from '../../../shared/ui/kit';
import { t } from '../../../shared/lib/i18n/i18n';
import { inlineVoiceDownload, voiceDownload } from '../../../shared/lib/nativeVoice';
import { pushHolding, pushLoading, pushRecognising, pushToggled, stopWakeWord, voiceNotice, voiceTranscript, wakeArmed, wakeLoading, wakePhrase, wakeSession } from '../model/voiceInput';

const standaloneDownload = computed(() => {
  const running = voiceDownload.value;
  return running && (running.role !== 'dictation' || running.id !== inlineVoiceDownload.value) ? running : null;
});
const status = computed(() => {
  const download = standaloneDownload.value;
  if (download) {
    return download.verifying
      ? t('voice.verifying', { name: download.name })
      : t('voice.downloading', { name: download.name, percent: download.percent, total: download.totalMb });
  }
  if (pushLoading.value || wakeLoading.value) return t('voice.loadingModel');
  if (pushHolding.value) return pushToggled.value ? t('voice.toggled') : t('voice.holding');
  if (pushRecognising.value) return t('voice.recognising');
  const session = wakeSession.value;
  if (!session) return '';
  return wakeArmed.value ? t('voice.armed', { name: session.name }) : t('voice.wake', { phrase: wakePhrase.value, name: session.name });
});
</script>

<template>
  <div v-if="status || voiceNotice" class="voice" role="status" data-testid="voice-indicator" :data-mode="standaloneDownload ? 'download' : pushLoading || wakeLoading ? 'loading' : pushHolding ? 'push' : wakeSession ? 'wake' : undefined">
    <template v-if="status">
      <Mic class="mic" :size="14" />
      <span class="status" data-testid="voice-status">{{ status }}</span>
      <span v-if="voiceTranscript" class="transcript" data-testid="voice-transcript">{{ voiceTranscript }}</span>
      <VButton v-if="wakeSession && !pushHolding" class="off" :label="t('voice.off')" text severity="secondary" size="small" data-testid="voice-wake-off" @click="stopWakeWord" />
    </template>
    <span v-if="voiceNotice" class="notice" data-testid="voice-notice">{{ voiceNotice }}</span>
  </div>
</template>

<style scoped>
.voice {
  position: fixed;
  bottom: var(--vr-space-6);
  left: 50%;
  z-index: 1100;
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--vr-space-2);
  width: max-content;
  max-width: min(640px, calc(100vw - 2 * var(--vr-space-4)));
  padding: var(--vr-space-2) var(--vr-space-3);
  font-size: var(--vr-font-size-sm);
  color: var(--vr-color-text);
  background: var(--vr-color-surface-raised);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-lg);
  box-shadow: var(--vr-shadow-popover);
  transform: translateX(-50%);
}

.mic {
  flex: none;
  color: var(--vr-color-danger);
}

.status {
  flex: 0 1 auto;
  min-width: 0;
  overflow-wrap: anywhere;
  font-variant-numeric: tabular-nums;
}

.transcript {
  flex: 1 1 160px;
  min-width: 0;
  color: var(--vr-color-text-muted);
  overflow-wrap: anywhere;
}

.notice {
  min-width: 0;
  overflow-wrap: anywhere;
}

.off {
  flex: none;
}
</style>
