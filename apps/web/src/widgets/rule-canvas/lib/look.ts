import type { Component } from 'vue';
import type { RunTone, StepKind, StepState } from '../../../entities/rule';
import { Bot, Check, CircleDashed, CircleQuestionMark, Hourglass, MessageSquare, SkipForward, Split, X, Zap } from '../../../shared/ui/icons';

export const KIND_ICON: Record<StepKind | 'trigger', Component> = { trigger: Zap, send_prompt: Bot, post: MessageSquare, ask: CircleQuestionMark, wait: Hourglass, if: Split };

export const STATE_ICON: Record<StepState, Component> = { done: Check, waiting: Hourglass, failed: X, skipped: SkipForward, not_reached: CircleDashed, pending: CircleDashed, unknown: CircleQuestionMark };

export const LEGEND: readonly StepState[] = ['done', 'waiting', 'failed', 'skipped', 'not_reached'];

export const STATE_COLOR: Record<StepState, string> = {
  done: 'var(--vr-color-success)',
  waiting: 'var(--vr-status-feedback)',
  failed: 'var(--vr-status-crashed)',
  skipped: 'var(--vr-status-idle)',
  not_reached: 'var(--vr-status-idle)',
  pending: 'var(--vr-status-idle)',
  unknown: 'var(--vr-status-idle)',
};

export const RUN_COLOR: Record<RunTone, string> = {
  done: 'var(--vr-color-success)',
  failed: 'var(--vr-status-crashed)',
  running: 'var(--vr-status-running)',
  other: 'var(--vr-color-text-muted)',
};

export const BADGED_STATUS: readonly string[] = ['pending', 'denied', 'disabled'];

const KNOWN_RUN = ['live', 'done', 'failed', 'abandoned'] as const;
export const runStatusKey = (status: string) => KNOWN_RUN.find((known) => known === status) ?? null;
