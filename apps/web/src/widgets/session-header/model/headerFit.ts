import { nextTick, onBeforeUnmount, ref, watch, type Ref } from 'vue';

const FIT_TIERS = 4;

export function useHeaderFit(element: Ref<HTMLElement | null>, enabled: Ref<boolean>) {
  const tier = ref(0);
  let running = false;
  let again = false;
  let resizes: ResizeObserver | undefined;
  let mutations: MutationObserver | undefined;

  async function fit() {
    const el = element.value;
    if (!el) return;
    if (running) {
      again = true;
      return;
    }
    running = true;
    try {
      let next = 0;
      if (enabled.value) {
        tier.value = 0;
        await nextTick();
        while (el.scrollWidth > el.clientWidth && next < FIT_TIERS) {
          next += 1;
          tier.value = next;
          await nextTick();
        }
      }
      tier.value = next;
    } finally {
      running = false;
      mutations?.takeRecords();
    }
    if (again) {
      again = false;
      void fit();
    }
  }

  function stop() {
    resizes?.disconnect();
    mutations?.disconnect();
  }

  watch(
    [element, enabled],
    ([el]) => {
      stop();
      if (!el) return;
      resizes = new ResizeObserver(() => void fit());
      resizes.observe(el);
      mutations = new MutationObserver(() => void fit());
      mutations.observe(el, { childList: true, subtree: true, characterData: true });
      void fit();
    },
    { flush: 'post' },
  );

  onBeforeUnmount(stop);
  return tier;
}
