export type HoldToTalkIssue = 'denied' | 'short' | 'empty' | 'failed' | 'offline' | 'downloading' | 'loading' | 'phrase';

export type DraftContext = { before?: string; after?: string; selected?: string };

export type TakeOptions = {
  handsFree: boolean;
  wakePhrase: string;
  modelId?: string;
  repoDir?: string;
  draftContext?: DraftContext;
  skipCleanup?: boolean;
  localOnly?: boolean;
};

export type TakeEvents = {
  downloading?: (modelId: string, role: string) => void;
  loading?: (modelId: string) => void;
  listening?: () => void;
  woke: () => void;
  speech: () => void;
  interim: (text: string) => void;
  end: (text: string, issue: HoldToTalkIssue | null, cleanupNotice?: string, errorMessage?: string) => void;
};

export type Take = { stop: () => void; abort: () => void };

export type DictationEngine = { supported: boolean; open: (options: TakeOptions, events: TakeEvents) => Take };
