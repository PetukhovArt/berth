<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, shallowRef, useTemplateRef, watch } from 'vue';
import { isDesktop } from '../../../bridge';
import { claimVoiceMic } from '../model/voiceInput';
import SpeechActionButton from '../../../shared/ui/SpeechActionButton.vue';
import VoiceModeStrip from '../../../shared/ui/VoiceModeStrip.vue';
import { useSettings } from '../../../shared/config/settings/store';
import { useHoldToTalk } from '../../../shared/lib/dictation';
import { t } from '../../../shared/lib/i18n/i18n';
import { voiceModels, voiceSetup } from '../../../shared/lib/nativeVoice';

const props = defineProps<{ disabled: boolean }>();
const prompt = defineModel<string>({ required: true });
const active = defineModel<boolean>('active', { required: true });
const emit = defineEmits<{ edit: [] }>();
const { values } = useSettings();
const localModel = () => {
  const models = voiceModels.value;
  const id = values.value['voice.model'] || models?.defaultModelId;
  return models?.catalog.some((model) => model.id === id && model.installed && !model.downloading && !model.verifying) ? id : undefined;
};
const notice = shallowRef('');
const strip = useTemplateRef<InstanceType<typeof VoiceModeStrip>>('strip');
let release: (() => void) | undefined;

const talk = useHoldToTalk({
  localModel,
  onSend: (text) => {
    prompt.value = prompt.value.trimEnd() ? [prompt.value.trimEnd(), text].join('\n') : text;
    void nextTick(() => emit('edit'));
  },
  onSettled: freeMic,
  onIssue: (issue, message) => {
    if (issue === 'denied') notice.value = t('agents.sessionView.chatTalkDenied');
    else if (issue === 'short') notice.value = t('agents.sessionView.chatTalkShort');
    else if (issue === 'empty') notice.value = t('agents.sessionView.chatTalkEmpty');
    else notice.value = message || t('agents.sessionView.chatTalkFailed');
    void nextTick(() => emit('edit'));
  },
});

const blocked = computed(() => {
  if (talk.supported) return '';
  if (!isDesktop) return t('agents.newSession.voiceLocalUnavailable');
  if (voiceSetup.value?.platformSupported === false) return t('voice.unsupported');
  if (voiceModels.value?.supported === false) return t('voice.settings.setup.title');
  return t('agents.newSession.voiceLocalSetup');
});
const capturing = computed(() => talk.holding.value || talk.recognising.value);
const recording = computed(() => talk.holding.value && talk.ready.value);
watch(capturing, (value) => { active.value = value; }, { flush: 'sync' });

function freeMic() {
  release?.();
  release = undefined;
}

function end() {
  talk.stopListening();
  freeMic();
}

function dismiss() {
  end();
  void nextTick(() => emit('edit'));
}

function start() {
  if (props.disabled || capturing.value) return;
  if (blocked.value) {
    notice.value = blocked.value;
    return;
  }
  notice.value = '';
  release = claimVoiceMic(end);
  talk.hold();
  if (!talk.holding.value) return freeMic();
  void nextTick(() => strip.value?.focusStop());
}

watch(recording, (value) => { if (value) void nextTick(() => strip.value?.focusStop()); });
watch(() => props.disabled, (disabled) => { if (disabled) end(); });
onBeforeUnmount(end);
</script>

<template>
  <VoiceModeStrip v-if="capturing" ref="strip" scope="new-session" :mode="recording ? 'record' : 'prepare'"
    :status="t(recording ? 'chat.recording' : talk.recognising.value ? 'voice.recognising' : talk.loadingModel.value ? 'voice.loadingModel' : 'voice.startingMic')"
    @discard="dismiss" @stop="talk.letGo" />
  <SpeechActionButton v-else dictation class="prompt-voice-action" :class="{ 'prompt-voice-unavailable': blocked }"
    :label="t('chat.dictate')" :disabled="disabled" :reason="blocked" data-testid="new-session-dictate" @activate="start" />
  <p v-if="notice" class="prompt-voice-note" role="status" data-testid="new-session-dictation-note">{{ notice }}</p>
</template>

<style scoped>
.prompt-voice-action {
  position: absolute;
  top: 5px;
  right: 5px;
  min-width: 32px;
  min-height: 32px;
  border-radius: var(--vr-radius-full);
}

.prompt-voice-unavailable {
  color: var(--vr-color-text-muted);
}

.prompt-voice-note {
  margin: 0 var(--vr-space-3) var(--vr-space-2);
  color: var(--vr-color-text-muted);
  font-size: var(--vr-font-size-xs);
}

@media (pointer: coarse) {
  .prompt-voice-action.p-button.p-button-icon-only {
    min-width: 44px;
    min-height: 44px;
  }
}
</style>
