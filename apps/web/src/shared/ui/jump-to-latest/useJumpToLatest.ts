import { onBeforeUnmount, shallowRef, watch, type ShallowRef } from 'vue';
import { isMotionEnabled } from '../kit';

export function useJumpToLatest(scroller: Readonly<ShallowRef<HTMLElement | null>>, pinPx: number) {
  const away = shallowRef(false);
  const unseen = shallowRef(false);
  let resize: ResizeObserver | undefined;

  const measure = () => {
    const el = scroller.value;
    if (!el?.clientHeight) return;
    away.value = el.scrollHeight - el.scrollTop - el.clientHeight >= pinPx;
    if (!away.value) unseen.value = false;
  };

  watch(
    scroller,
    (el, old) => {
      old?.removeEventListener('scroll', measure);
      resize?.disconnect();
      if (!el) return;
      el.addEventListener('scroll', measure, { passive: true });
      resize = new ResizeObserver(measure);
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

  return { away, unseen, markUnseen, jump };
}
