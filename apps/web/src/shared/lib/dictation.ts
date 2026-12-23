import { onBeforeUnmount, shallowRef } from 'vue';
import { isDesktop } from '../../bridge';
import { nativeEngine } from './nativeVoice';
import { hostPlatform } from './platform';
import { stripSpeechFillers } from './speechFillers';
import type { DictationEngine, DraftContext, HoldToTalkIssue, Take } from './speechEngine';

interface RecognitionResult {
  readonly isFinal: boolean;
  readonly 0: { readonly transcript: string };
}
interface RecognitionEvent {
  readonly resultIndex: number;
  readonly results: ArrayLike<RecognitionResult>;
}
interface Recognition {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onstart: (() => void) | null;
  onaudiostart?: (() => void) | null;
  onresult: ((event: RecognitionEvent) => void) | null;
  onerror: ((event: { error: string }) => void) | null;
  onend: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
}
type RecognitionCtor = new () => Recognition;

const MIN_HOLD_MS = 400;
const PAUSE_MS = 1600;
const START_TIMEOUT_MS = 8000;
const STOP_TIMEOUT_MS = 1800;

function recognitionCtor(): RecognitionCtor | null {
  const scope = window as unknown as { SpeechRecognition?: RecognitionCtor; webkitSpeechRecognition?: RecognitionCtor };
  return scope.SpeechRecognition ?? scope.webkitSpeechRecognition ?? null;
}

export type { HoldToTalkIssue };

type DictationOptions = {
  onSend: (text: string) => void | Promise<void>;
  onIssue: (issue: HoldToTalkIssue, errorMessage?: string) => void;
  onCleanupNotice?: (notice: string) => void;
  onSpeech?: () => void;
  onWoke?: () => void;
  onSettled?: () => void;
  wakePhrase?: () => string;
  repoDir?: () => string | undefined;
  draftContext?: () => DraftContext | undefined;
  localModel?: () => string | undefined;
};

export function speechLang(): string {
  return document.documentElement.lang === 'ru' ? 'ru-RU' : 'en-US';
}

const browserEngine: DictationEngine = {
  get supported() {
    return recognitionCtor() !== null && !(isDesktop && hostPlatform.value.os === 'windows');
  },
  open(options, events) {
    const Ctor = recognitionCtor();
    if (!Ctor) {
      queueMicrotask(() => events.end('', 'failed'));
      return { stop: () => undefined, abort: () => undefined };
    }
    const recognition = new Ctor();
    let committedFinal = '';
    let sessionFinal = '';
    let sessionInterim = '';
    let lastTranscript = '';
    let stopped = false;
    let started = false;
    let ended = false;
    let failure: HoldToTalkIssue | null = null;
    let startTimer: ReturnType<typeof setTimeout> | undefined;
    let pauseTimer: ReturnType<typeof setTimeout> | undefined;
    let stopTimer: ReturnType<typeof setTimeout> | undefined;
    const combined = () => [committedFinal, sessionFinal, sessionInterim].filter(Boolean).join(' ').replace(/\s+/g, ' ').trim();
    const markListening = () => {
      if (ended || started) return;
      started = true;
      clearTimeout(startTimer);
      events.listening?.();
    };
    const finishOnce = () => {
      if (ended) return;
      ended = true;
      clearTimeout(startTimer);
      clearTimeout(pauseTimer);
      clearTimeout(stopTimer);
      recognition.onstart = null;
      recognition.onaudiostart = null;
      recognition.onend = null;
      recognition.onresult = null;
      recognition.onerror = null;
      events.end(combined() || lastTranscript, failure);
    };
    recognition.lang = speechLang();
    recognition.continuous = true;
    recognition.interimResults = true;
    recognition.onstart = markListening;
    recognition.onaudiostart = markListening;
    recognition.onresult = (e) => {
      markListening();
      events.speech();
      let nextFinal = '';
      let nextInterim = '';
      for (let i = 0; i < e.results.length; i += 1) {
        const result = e.results[i];
        const piece = result?.[0]?.transcript?.trim() ?? '';
        if (!piece) continue;
        if (result?.isFinal) nextFinal = (nextFinal + ' ' + piece).trim();
        else nextInterim = (nextInterim + ' ' + piece).trim();
      }
      sessionFinal = nextFinal;
      sessionInterim = nextInterim;
      const text = combined();
      if (text) lastTranscript = text;
      events.interim(text || lastTranscript);
      if (!options.handsFree) return;
      clearTimeout(pauseTimer);
      pauseTimer = setTimeout(() => {
        if (stopped || !text) return;
        stopped = true;
        try { recognition.stop(); } catch { finishOnce(); }
        stopTimer = setTimeout(finishOnce, STOP_TIMEOUT_MS);
      }, PAUSE_MS);
    };
    recognition.onerror = (e) => {
      if (e.error === 'not-allowed' || e.error === 'service-not-allowed') {
        failure = 'denied';
        finishOnce();
      } else if (e.error !== 'no-speech' && e.error !== 'aborted') {
        failure = 'failed';
      }
    };
    recognition.onend = () => {
      if (!stopped && !failure && !ended) {
        if (sessionFinal) committedFinal = (committedFinal + ' ' + sessionFinal).trim();
        else if (sessionInterim) committedFinal = (committedFinal + ' ' + sessionInterim).trim();
        sessionFinal = '';
        sessionInterim = '';
        try {
          recognition.start();
          return;
        } catch {
          finishOnce();
          return;
        }
      }
      finishOnce();
    };
    startTimer = setTimeout(() => {
      if (started || ended) return;
      failure = 'failed';
      try { recognition.abort(); } catch {}
      finishOnce();
    }, START_TIMEOUT_MS);
    try {
      recognition.start();
    } catch {
      clearTimeout(startTimer);
      recognition.onend = null;
      queueMicrotask(() => {
        if (!ended) {
          ended = true;
          events.end('', 'failed');
        }
      });
    }
    return {
      stop: () => {
        if (ended) return;
        stopped = true;
        clearTimeout(startTimer);
        clearTimeout(pauseTimer);
        clearTimeout(stopTimer);
        stopTimer = setTimeout(finishOnce, STOP_TIMEOUT_MS);
        try {
          recognition.stop();
        } catch {
          finishOnce();
        }
      },
      abort: () => {
        ended = true;
        stopped = true;
        clearTimeout(startTimer);
        clearTimeout(pauseTimer);
        clearTimeout(stopTimer);
        recognition.onstart = null;
        recognition.onaudiostart = null;
        recognition.onend = null;
        recognition.onresult = null;
        recognition.onerror = null;
        try { recognition.abort(); } catch {}
      },
    };
  },
};

const engine = (): DictationEngine => (nativeEngine?.supported ? nativeEngine : browserEngine);

export function useHoldToTalk(options: DictationOptions) {
  const dictation = createDictation(options);
  onBeforeUnmount(dictation.stopListening);
  return dictation;
}

export function createDictation(options: DictationOptions) {
  const isSupported = () => options.localModel
    ? nativeEngine?.supported === true && !!options.localModel()
    : nativeEngine?.supported === true || browserEngine.supported;
  const holding = shallowRef(false);
  const loadingModel = shallowRef(false);
  const ready = shallowRef(false);
  const downloadingModel = shallowRef<string | null>(null);
  const recognising = shallowRef(false);
  const transcript = shallowRef('');
  let take: Take | null = null;
  let owner: object | null = null;
  let startedAt = 0;
  let handsFree = false;

  function reset() {
    owner = null;
    take = null;
    holding.value = false;
    ready.value = false;
    downloadingModel.value = null;
    loadingModel.value = false;
    recognising.value = false;
    transcript.value = '';
  }

  function finish(text: string, issue: HoldToTalkIssue | null, cleanupNotice?: string, errorMessage?: string) {
    const heldFor = Date.now() - startedAt;
    const free = handsFree;
    const prompt = options.wakePhrase ? text : stripSpeechFillers(text).trim();
    reset();
    if (issue) options.onIssue(issue, errorMessage);
    else if (!prompt) {
      if (!free) options.onIssue(heldFor < MIN_HOLD_MS ? 'short' : 'empty');
    } else {
      if (cleanupNotice) options.onCleanupNotice?.(cleanupNotice);
      void options.onSend(prompt);
    }
    options.onSettled?.();
  }

  function begin(free: boolean) {
    if (!isSupported() || owner) return;
    handsFree = free;
    startedAt = Date.now();
    transcript.value = '';
    holding.value = true;
    ready.value = false;
    downloadingModel.value = null;
    loadingModel.value = false;
    const token = {};
    owner = token;
    const opened = engine().open(
      {
        handsFree: free,
        wakePhrase: free ? (options.wakePhrase?.() ?? '') : '',
        repoDir: options.repoDir?.(),
        draftContext: options.draftContext?.(),
        modelId: options.localModel?.(),
        localOnly: !!options.localModel,
      },
      {
        downloading: (modelId, role) => {
          if (owner === token && role === 'dictation') downloadingModel.value = modelId;
        },
        loading: () => {
          if (owner !== token) return;
          downloadingModel.value = null;
          loadingModel.value = true;
        },
        listening: () => {
          if (owner !== token) return;
          downloadingModel.value = null;
          loadingModel.value = false;
          ready.value = true;
        },
        woke: () => {
          if (owner === token) options.onWoke?.();
        },
        speech: () => {
          if (owner === token) options.onSpeech?.();
        },
        interim: (text) => {
          if (owner === token) transcript.value = text;
        },
        end: (text, issue, cleanupNotice, errorMessage) => {
          if (owner === token) finish(text, issue, cleanupNotice, errorMessage);
        },
      },
    );
    if (owner === token) take = opened;
  }

  function abort() {
    const current = take;
    reset();
    current?.abort();
  }

  function settle() {
    if (!holding.value || !take) return;
    holding.value = false;
    ready.value = false;
    downloadingModel.value = null;
    recognising.value = true;
    take.stop();
  }

  function listen() {
    begin(true);
  }

  function stopListening() {
    if (owner) abort();
  }

  function hold() {
    begin(false);
  }

  function letGo() {
    settle();
  }

  return {
    get supported() {
      return isSupported();
    },
    holding,
    loadingModel,
    ready,
    downloadingModel,
    recognising,
    transcript,
    hold,
    letGo,
    listen,
    stopListening,
  };
}
