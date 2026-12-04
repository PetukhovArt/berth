import { nextTick, onBeforeUnmount, ref, watch, type Ref } from 'vue';

const FIT_TIERS = 6;
const READABLE_TITLE_REM = 8;

export function useHeaderFit(element: Ref<HTMLElement | null>, enabled: Ref<boolean>, title: Ref<HTMLElement | null>, nameFirst = 0) {
  const tier = ref(0);
  let running = false;
  let again = false;
  let resizes: ResizeObserver | undefined;
  let mutations: MutationObserver | undefined;

  function overflowing(el: HTMLElement) {
    if (el.scrollWidth > el.clientWidth) return true;
    const style = getComputedStyle(el);
    const end = el.getBoundingClientRect().right - parseFloat(style.borderRightWidth) - parseFloat(style.paddingRight);
    return Array.from(el.children).some((child) => child.getBoundingClientRect().right > end + 0.5);
  }

  function squeezed(next: number) {
    const el = title.value;
    if (!el) return false;
    const row = el.parentElement;
    if (row && row.scrollWidth > row.clientWidth) return true;
    if (el.scrollWidth <= el.clientWidth) return false;
    if (next < nameFirst) return true;
    return el.clientWidth < READABLE_TITLE_REM * parseFloat(getComputedStyle(document.documentElement).fontSize);
  }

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
        while ((overflowing(el) || squeezed(next)) && next < FIT_TIERS) {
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
      mutations = new MutationObserver(() => {
        if (!running) void fit();
      });
      mutations.observe(el, { childList: true, subtree: true, characterData: true });
      void fit();
    },
    { flush: 'post' },
  );

  onBeforeUnmount(stop);
  return tier;
}
