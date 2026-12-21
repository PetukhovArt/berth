import type { TranscriptMessage } from '../../../entities/session';

export type SessionActivity = Omit<NonNullable<TranscriptMessage['childActivity']>, 'output'> & { key: string };
const PROCESS_TOOLS = new Set(['Bash', 'exec_command', 'local_shell', 'shell', 'run_terminal_command', 'commandExecution']);

function processState(message: TranscriptMessage, live: boolean): SessionActivity['state'] {
  if (message.failed || message.toolStatus === 'failed' || (message.exit !== undefined && message.exit !== 0)) return 'failed';
  if (message.exit === 0 || message.toolStatus === 'completed') return 'done';
  if (message.toolStatus === 'cancelled' || message.toolStatus === 'canceled') return 'stopped';
  if (live && message.toolStatus === 'in_progress') return 'running';
  if (live && message.toolStatus === 'pending') return 'pending';
  return 'unknown';
}

export function sessionActivities(messages: readonly TranscriptMessage[], live: boolean): SessionActivity[] {
  const activities = new Map<string, SessionActivity>();
  for (const message of messages) {
    if (message.shell === 'output') continue;
    if (message.childActivity) {
      const { kind, title, state, detail, demo } = message.childActivity;
      activities.set(message.key, { key: message.key, kind, title, state, detail, demo });
      continue;
    }
    const shell = message.shell === 'command' || PROCESS_TOOLS.has(message.tool ?? '');
    if (message.subagent || (!shell && message.toolKind !== 'execute')) continue;
    if (message.shell === 'command' && !message.toolSubject && /^\/[^/\s]+(?:\s|$)/.test(message.text)) continue;
    const title = message.toolSubject ?? (shell ? message.text : '');
    activities.set(message.key, { key: message.key, kind: 'command', title, state: processState(message, live) });
  }
  return [...activities.values()];
}
