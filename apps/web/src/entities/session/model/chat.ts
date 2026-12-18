import { computed, shallowRef, watch } from 'vue';
import { acpEditQueued, acpMcpControl, acpMcpStatus, acpPrompt, acpRemoveQueued, acpSendQueuedNow, answerFeedbackForm, setConfigOption, useBerth, type AcpAnswers, type AcpAttachmentUpload, type AcpMcpAction } from './berth';
import { acpFullDetail, acpPlan, acpRewinds, isTerminalReturn, withTerminalHistory } from './acpChat';
import { isHarness, readTranscript, type TranscriptMessage } from './external';
import { useChatHistory } from './chatHistory';

export function useChat(agent: string, visible: () => boolean) {
  const history = useChatHistory(agent, visible);
  const { items } = history;
  const berth = useBerth();
  const source = computed(() => berth?.entities.value.agents.get(agent));
  const terminalReturn = computed(() => items.value.findLast(({ item }) => isTerminalReturn(item))?.seq);
  const terminalHistory = shallowRef<TranscriptMessage[]>([]);
  watch([() => source.value?.kind, () => source.value?.session_id, terminalReturn], async ([harness, id, returned], _, onCleanup) => {
    terminalHistory.value = [];
    if (!returned || !isHarness(harness) || !id) return;
    let active = true;
    onCleanup(() => { active = false; });
    const history = await readTranscript({ harness, id }, 1000).catch(() => []);
    if (active) terminalHistory.value = history;
  }, { immediate: true });

  return {
    ...history,
    detailText: async (seq: number, id: string) => acpFullDetail(await history.detail(seq, id)),
    messages: computed(() => withTerminalHistory(items.value, terminalHistory.value)),
    plan: computed(() => acpPlan(history.liveItems.value)),
    rewinds: computed(() => acpRewinds(items.value, !history.hasOlder.value)),
    send: (text: string, uploads: AcpAttachmentUpload[] = []) => acpPrompt(agent, text, uploads),
    answer: (answers: AcpAnswers) => answerFeedbackForm(agent, answers),
    setOption: (id: string, value: string) => setConfigOption(agent, id, value),
    editQueued: (id: number, text: string) => acpEditQueued(agent, id, text),
    removeQueued: (id: number) => acpRemoveQueued(agent, id),
    sendQueuedNow: (id: number) => acpSendQueuedNow(agent, id),
    refreshMcp: () => acpMcpStatus(agent),
    controlMcp: (server: string, action: AcpMcpAction) => acpMcpControl(agent, server, action),
  };
}
