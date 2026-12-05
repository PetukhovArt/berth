import { computed, shallowRef, watch, type Ref } from 'vue';
import type { OrgChange, OrgProposal, RuleCanvases } from '../../../entities/rule';
import { describeError } from '../../../entities/session';
import { applyOrgProposal } from './edit';

type Applied = { proposal: OrgProposal; count: number; at: number };

export function useOrgProposals(canvases: Readonly<Ref<RuleCanvases | null>>, refresh: () => Promise<void>) {
  const proposals = computed<OrgProposal[]>(() => canvases.value?.team?.canvas?.proposals ?? []);
  const open = shallowRef(false);
  const picked = shallowRef<string | null>(null);
  const ticked = shallowRef<ReadonlySet<number>>(new Set());
  const busy = shallowRef(false);
  const failure = shallowRef<string | null>(null);
  const applied = shallowRef<Applied | null>(null);

  const proposal = computed<OrgProposal | null>(() => applied.value?.proposal ?? proposals.value.find((each) => each.id === picked.value) ?? proposals.value[0] ?? null);
  const chosen = computed<OrgChange[]>(() => proposal.value?.changes.filter((_, index) => ticked.value.has(index)) ?? []);
  const overlay = computed<OrgChange[] | null>(() => (open.value && proposal.value && !applied.value ? chosen.value : null));

  watch(
    () => proposal.value?.id ?? null,
    () => {
      ticked.value = new Set(proposal.value?.changes.map((_, index) => index) ?? []);
      failure.value = null;
    },
    { immediate: true },
  );
  watch(proposals, (all) => {
    if (!all.length && !applied.value) open.value = false;
  });

  function tick(index: number, on: boolean) {
    const next = new Set(ticked.value);
    if (on) next.add(index);
    else next.delete(index);
    ticked.value = next;
  }

  function pick(id: string) {
    picked.value = id;
  }

  function toggle() {
    if (open.value) close();
    else open.value = true;
  }

  function close() {
    open.value = false;
    applied.value = null;
    failure.value = null;
  }

  async function apply(asProposed: boolean) {
    const target = proposal.value;
    if (!target || busy.value || applied.value) return;
    const changes = asProposed ? target.changes : chosen.value;
    if (!changes.length) return;
    busy.value = true;
    failure.value = null;
    try {
      await applyOrgProposal(target.id, asProposed || changes.length === target.changes.length ? null : changes);
      applied.value = { proposal: target, count: changes.length, at: Date.now() };
      await refresh();
    } catch (error) {
      failure.value = describeError(error);
    } finally {
      busy.value = false;
    }
  }

  return { proposals, proposal, open, ticked, busy, failure, applied, overlay, tick, pick, toggle, close, apply };
}
