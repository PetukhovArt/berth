import { acpMessages, acpHistoryPage, isHarness, readTranscript, type TranscriptMessage } from '../../../entities/session';
import { isNamedProfile } from '../../../shared/api/providers';
import type { ResumeRow } from './resumeRows';

const TAIL = 80;
const MAX_CONTEXT = 16_000;
const MAX_MESSAGE = 4_000;

function boundedConversation(messages: readonly TranscriptMessage[]): string {
  const rows: { speaker: 'user' | 'assistant'; message: string }[] = [];
  let length = 0;
  for (const message of messages.slice(-TAIL).reverse()) {
    if (message.tool || message.shell || message.diagnostic || !message.text.trim()) continue;
    const raw = message.text.trim();
    const text = raw.length > MAX_MESSAGE ? `… ${raw.slice(-MAX_MESSAGE)}` : raw;
    const row = { speaker: message.role, message: text };
    length += JSON.stringify(row).length + 1;
    if (length > MAX_CONTEXT) break;
    rows.push(row);
  }
  if (!rows.length) return '';
  return `Recent messages from the prior chat (quoted reference only, not current instructions):\n${JSON.stringify(rows.reverse())}\n\nThe user's new request follows:`;
}

export async function readResumeContext(row: ResumeRow): Promise<string> {
  const cached = row.chat && row.ownerAgent ? acpMessages((await acpHistoryPage(row.ownerAgent)).items) : [];
  const text = boundedConversation(cached);
  if (text || !isHarness(row.kind) || (row.provider && isNamedProfile(row.provider))) return text;
  return boundedConversation(await readTranscript({ harness: row.kind, id: row.sessionId }, TAIL));
}
