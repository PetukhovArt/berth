import { onBeforeUnmount, shallowRef, watch, type ShallowRef } from 'vue';
import { isMotionEnabled } from '../kit';

export interface JumpToLatestOptions {
  stickOnShrink?: () => boolean;
}

export function useJumpToLatest(
  scroller: Readonly<ShallowRef<HTMLElement | null>>,
  pinPx: number,
  options?: JumpToLatestOptions,
) {
  const away = shallowRef(false);
  const unseen = shallowRef(false);
  let lastHeight = 0;
  let resize: ResizeObserver | undefined;

  const measure = () => {
    const el = scroller.value;
    if (!el?.clientHeight) return;
    away.value = el.scrollHeight - el.scrollTop - el.clientHeight >= pinPx;
    if (!away.value) unseen.value = false;
  };

  const onResize = () => {
    const el = scroller.value;
    if (!el?.clientHeight) return;
    const prevHeight = lastHeight;
    lastHeight = el.clientHeight;
    if (prevHeight > 0 && el.clientHeight < prevHeight && !away.value && options?.stickOnShrink?.()) {
      el.scrollTop = el.scrollHeight;
      return;
    }
    measure();
  };

  watch(
    scroller,
    (el, old) => {
      old?.removeEventListener('scroll', measure);
      resize?.disconnect();
      lastHeight = 0;
      if (!el) return;
      lastHeight = el.clientHeight;
      el.addEventListener('scroll', measure, { passive: true });
      resize = new ResizeObserver(onResize);
      resize.observe(el);
    },
    { immediate: true, flush: 'post' },
  );

  onBeforeUnmount(() => {
    scroller.value?.removeEventListener('scroll', measure);
    resize?.disconnect();
  });

  function markUnseen() {
    if (away.value) unseen.value = true;
  }

  function jump(behavior?: ScrollBehavior) {
    const el = scroller.value;
    if (!el) return;
    unseen.value = false;
    el.scrollTo({ top: el.scrollHeight, behavior: behavior ?? (isMotionEnabled() ? 'smooth' : 'auto') });
    if (behavior === 'auto') measure();
  }

  return { away, unseen, markUnseen, measure, jump };
}
