import { computed, shallowRef } from 'vue';
import { closeChannel, createHostChannel, invoke, isDesktop, listen } from '../../bridge';
import { useSettings } from '../config/settings/store';
import { hostPlatform } from './platform';
import type { DictationEngine, HoldToTalkIssue, Take, TakeEvents, TakeOptions } from './speechEngine';

type AccuracyEntry = { grade: string; errorPercent: number };
type SpeedEntry = { cpu: number | null; accelerated: number | null };
type ModelBenchmark = { accuracy: Record<string, AccuracyEntry>; secondsPer30s: SpeedEntry };

export type VoiceCatalogEntry = {
  id: string;
  name: string;
  description: string;
  filename: string;
  size: number;
  license: string;
  languages: string[];
  benchmark: ModelBenchmark | null;
  recommended: boolean;
  supportsStreaming: boolean;
  supportsLanguageDetection: boolean;
  supportsTranslation: boolean;
  installed: boolean;
  linked: boolean;
  localPath: string | null;
  downloading: boolean;
  verifying: boolean;
  received: number | null;
  total: number;
  error: string | null;
  custom: boolean;
};

type AuxModelState = {
  id: string;
  ready: boolean;
  bytes: number;
  received: number | null;
  verifying: boolean;
  error: string | null;
};

type ComputeDevice = {
  id: string;
  name: string;
  description: string;
  kind: string;
  available: boolean;
  reason: string | null;
};

type AudioInputDevice = {
  id: string;
  name: string;
  isDefault: boolean;
};

export type VoiceModels = {
  supported: boolean;
  dir: string | null;
  defaultModelId: string;
  benchmarkSource: string;
  benchmarkTier: 'cpu' | 'accelerated';
  loadedModelId: string | null;
  loadedBackend: string | null;
  gpuCompiled: boolean;
  gpuAvailable: boolean;
  gpuUnavailableReason: string | null;
  devices: ComputeDevice[];
  microphones: AudioInputDevice[];
  catalog: VoiceCatalogEntry[];
  wake: AuxModelState;
  vad: AuxModelState;
};

export type DictionaryEntry = { term: string; aliases: string[] };
export type SharedDictionaryResult = { path: string; entries: DictionaryEntry[]; error: string | null };
type VoiceSetupItem = { id: string; ready: boolean; detail: string | null };
export type VoiceSetupStatus = {
  supported: boolean;
  platformSupported: boolean;
  workingCopy: boolean;
  canInstall: boolean;
  rebuilding: boolean;
  items: VoiceSetupItem[];
};

type RunEvent =
  | { kind: 'downloading'; modelId: string; role: string }
  | { kind: 'loading'; modelId: string }
  | { kind: 'listening' | 'woke' | 'speech' }
  | { kind: 'partial'; text: string }
  | { kind: 'finished'; text: string; rawText?: string | null; cleanupNotice?: string | null }
  | { kind: 'failed'; issue: HoldToTalkIssue; message: string };

const MEGABYTE = 1024 * 1024;
const UNLOAD_SECONDS: Record<string, number> = {
  never: Number.MAX_SAFE_INTEGER,
  immediately: 0,
  '2m': 120,
  '5m': 300,
  '10m': 600,
  '15m': 900,
  '1h': 3600,
};

const available = isDesktop && hostPlatform.value.os !== 'linux';

export const voiceModels = shallowRef<VoiceModels | null>(null);
export const voiceSetup = shallowRef<VoiceSetupStatus | null>(null);

export const inlineVoiceDownload = shallowRef<string | null>(null);

export const voiceDownload = computed(() => {
  const state = voiceModels.value;
  if (!state) return null;
  const activeModel = state.catalog.find((m) => m.downloading || m.verifying);
  if (activeModel) {
    const received = activeModel.received ?? 0;
    const total = Math.max(activeModel.total, 1);
    return {
      id: activeModel.id,
      name: activeModel.name,
      role: 'dictation' as const,
      verifying: activeModel.verifying,
      percent: Math.min(100, Math.floor((received / total) * 100)),
      totalMb: Math.round(total / MEGABYTE),
    };
  }
  if (state.wake.received !== null || state.wake.verifying) {
    const received = state.wake.received ?? 0;
    const total = Math.max(state.wake.bytes, 1);
    return {
      name: 'Wake word',
      role: 'wake' as const,
      verifying: state.wake.verifying,
      percent: Math.min(100, Math.floor((received / total) * 100)),
      totalMb: Math.round(total / MEGABYTE),
    };
  }
  if (state.vad.received !== null || state.vad.verifying) {
    const received = state.vad.received ?? 0;
    const total = Math.max(state.vad.bytes, 1);
    return {
      name: 'Silero VAD',
      role: 'vad' as const,
      verifying: state.vad.verifying,
      percent: Math.min(100, Math.floor((received / total) * 100)),
      totalMb: Math.max(1, Math.round(total / MEGABYTE)),
    };
  }
  return null;
});

function dictionaryEntriesFromMap(map: Readonly<Record<string, string>>): DictionaryEntry[] {
  return Object.entries(map)
    .map(([term, rawAliases]) => ({
      term: term.trim(),
      aliases: rawAliases
        .split(',')
        .map((a) => a.trim())
        .filter(Boolean),
    }))
    .filter((entry) => entry.term.length > 0);
}

export async function refreshVoiceModels(): Promise<void> {
  if (!available) return;
  voiceModels.value = await invoke<VoiceModels>('voice_models');
}

export async function downloadVoiceModel(modelId: string): Promise<void> {
  voiceModels.value = await invoke<VoiceModels>('voice_download_model', { modelId });
}

export async function cancelVoiceDownload(modelId: string): Promise<void> {
  voiceModels.value = await invoke<VoiceModels>('voice_cancel_download', { modelId });
}

export async function removeVoiceModel(modelId: string): Promise<void> {
  voiceModels.value = await invoke<VoiceModels>('voice_remove_model', { modelId });
}

export async function removeVoiceModels(): Promise<void> {
  voiceModels.value = await invoke<VoiceModels>('voice_remove_models');
}

export async function linkLocalVoiceModels(path: string): Promise<void> {
  voiceModels.value = await invoke<VoiceModels>('voice_link_local', { path });
}

export async function unloadVoiceModel(): Promise<void> {
  voiceModels.value = await invoke<VoiceModels>('voice_unload');
}

export async function readSharedDictionary(repoDir: string): Promise<SharedDictionaryResult> {
  return invoke<SharedDictionaryResult>('voice_shared_dictionary_read', { repoDir });
}

export async function writeSharedDictionary(repoDir: string, entries: DictionaryEntry[]): Promise<void> {
  await invoke<void>('voice_shared_dictionary_write', { repoDir, entries });
}

export async function refreshVoiceSetup(): Promise<VoiceSetupStatus | null> {
  if (!available) return null;
  const next = await invoke<VoiceSetupStatus>('voice_setup_status');
  voiceSetup.value = next;
  return next;
}

export async function installVoiceSetup(): Promise<VoiceSetupStatus> {
  const next = await invoke<VoiceSetupStatus>('voice_setup_install');
  voiceSetup.value = next;
  return next;
}

if (available) {
  void refreshVoiceModels().catch(() => undefined);
  void refreshVoiceSetup().catch(() => undefined);
  void listen<VoiceModels>('voice-models', (event) => (voiceModels.value = event.payload));
}

function buildListenOptions(options: TakeOptions) {
  const { values } = useSettings();
  const s = values.value;
  const modelId = options.modelId || s['voice.model'] || voiceModels.value?.defaultModelId || 'handy-computer/parakeet-ultra-gguf';
  const unloadSecs = UNLOAD_SECONDS[s['voice.unloadAfter']] ?? 600;
  const cleanupEnabled = !options.localOnly && !options.skipCleanup && s['voice.cleanup.enabled'];
  const sendContext = cleanupEnabled && s['voice.cleanup.sendDraftContext'];
  return {
    modelId,
    requireExactModel: Boolean(options.modelId),
    localOnly: options.localOnly || undefined,
    language: s['voice.language'] || 'auto',
    wakePhrase: options.wakePhrase || null,
    handsFree: options.handsFree,
    streaming: s['voice.streaming'],
    filterSilence: s['voice.filterSilence'] && (!options.localOnly || voiceModels.value?.vad.ready === true),
    removeFillers: s['voice.removeFillers'],
    acceleration: s['voice.acceleration'] || 'auto',
    unloadAfterSecs: unloadSecs === Number.MAX_SAFE_INTEGER ? null : unloadSecs,
    microphone: s['voice.microphone'] || null,
    dictionary: dictionaryEntriesFromMap(s['voice.dictionary']),
    repoDir: options.repoDir || null,
    cleanup: cleanupEnabled
      ? {
          enabled: true,
          provider: s['voice.cleanup.provider'],
          model: s['voice.cleanup.model'] || null,
          customUrl: s['voice.cleanup.customUrl'] || null,
          customKey: null,
          prompt: s['voice.cleanup.prompt'] || null,
          draftBefore: sendContext ? (options.draftContext?.before ?? null) : null,
          draftAfter: sendContext ? (options.draftContext?.after ?? null) : null,
          selectedText: sendContext ? (options.draftContext?.selected ?? null) : null,
        }
      : null,
  };
}

function open(options: TakeOptions, events: TakeEvents): Take {
  let run: number | null = null;
  let pending: 'voice_stop' | 'voice_cancel' | null = null;
  let woke = false;
  let ended = false;
  const end = (text: string, issue: HoldToTalkIssue | null, cleanupNotice?: string, errorMessage?: string) => {
    if (ended) return;
    ended = true;
    closeChannel(channel);
    events.end(text, issue, cleanupNotice, errorMessage);
  };
  const channel = createHostChannel<RunEvent>((event) => {
    if (event.kind === 'downloading') events.downloading?.(event.modelId, event.role);
    else if (event.kind === 'loading') events.loading?.(event.modelId);
    else if (event.kind === 'listening') events.listening?.();
    else if (event.kind === 'woke') {
      woke = true;
      events.woke();
    } else if (event.kind === 'speech') events.speech();
    else if (event.kind === 'partial') events.interim(event.text);
    else if (event.kind === 'finished') end(woke ? `${options.wakePhrase} ${event.text}`.trim() : event.text, null, event.cleanupNotice ?? undefined);
    else if (event.kind === 'failed') end('', event.issue, undefined, event.message || undefined);
  });
  const send = (command: 'voice_stop' | 'voice_cancel') => {
    if (run === null) pending = command;
    else void invoke(command, { run }).catch(() => undefined);
  };
  invoke<number>('voice_listen', { options: buildListenOptions(options), onEvent: channel })
    .then((id) => {
      run = id;
      if (pending) send(pending);
    })
    .catch(() => end('', 'failed'));
  return {
    stop: () => send('voice_stop'),
    abort: () => {
      ended = true;
      closeChannel(channel);
      send('voice_cancel');
    },
  };
}

export function openModelTest(modelId: string, events: TakeEvents): Take {
  return open({ handsFree: false, wakePhrase: '', modelId, skipCleanup: true }, events);
}

export const nativeEngine: DictationEngine | null = available
  ? {
      get supported() {
        return voiceModels.value?.supported === true;
      },
      open,
    }
  : null;
