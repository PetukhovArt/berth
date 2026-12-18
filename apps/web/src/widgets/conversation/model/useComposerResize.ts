import { computed, shallowRef, watch, type ShallowRef } from 'vue';

type Input = Readonly<ShallowRef<{ $el: HTMLTextAreaElement } | null>>;
type Bounds = { min: number; max: number; current: number };
const STEP = 16;
const VERTICAL = ['line-height', 'padding-top', 'padding-bottom', 'border-top-width', 'border-bottom-width'];

export function useComposerResize(input: Input) {
  const height = shallowRef<number | null>(null);
  const bounds = shallowRef<Bounds | null>(null);
  let drag: { pointerId: number; y: number; height: number } | null = null;

  watch(input, (component, _, cleanup) => {
    const field = component?.$el;
    if (!field) return;
    const panel = field.closest<HTMLElement>('.conversation');
    let current = 0;
    let frame = 0;
    const measure = () => {
      if (!current) return;
      const style = getComputedStyle(field);
      const min = Math.ceil(VERTICAL.reduce((sum, prop) => sum + (Number.parseFloat(style.getPropertyValue(prop)) || 0), 0));
      const max = Math.max(min, Math.floor(Math.min(window.innerHeight * 0.4, (panel?.clientHeight ?? window.innerHeight) * 0.5)));
      const previous = bounds.value;
      if (previous?.min !== min || previous.max !== max || previous.current !== current) bounds.value = { min, max, current };
    };
    const observer = new ResizeObserver((entries) => {
      if (frame) cancelAnimationFrame(frame);
      frame = 0;
      const inputSize = entries.find((entry) => entry.target === field);
      if (inputSize) current = Math.round(inputSize.borderBoxSize[0]?.blockSize ?? field.getBoundingClientRect().height);
      measure();
    });
    observer.observe(field, { box: 'border-box' });
    if (panel) observer.observe(panel);
    const onWindowResize = () => {
      if (!frame) frame = requestAnimationFrame(() => {
        frame = 0;
        measure();
      });
    };
    window.addEventListener('resize', onWindowResize);
    cleanup(() => {
      observer.disconnect();
      window.removeEventListener('resize', onWindowResize);
      if (frame) cancelAnimationFrame(frame);
      drag = null;
    });
  }, { flush: 'post' });

  const style = computed(() => ({
    '--chat-input-height': height.value === null ? undefined : `${height.value}px`,
    '--chat-input-limit': bounds.value === null ? undefined : `${bounds.value.max}px`,
  }));

  function set(value: number) {
    if (!bounds.value) return;
    height.value = Math.max(bounds.value.min, Math.min(bounds.value.max, value));
  }

  function start(event: PointerEvent) {
    if (event.button !== 0 || !event.isPrimary || drag || !(event.currentTarget instanceof HTMLElement) || !bounds.value) return;
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    drag = { pointerId: event.pointerId, y: event.clientY, height: bounds.value.current };
  }

  function move(event: PointerEvent) {
    if (drag?.pointerId !== event.pointerId) return;
    const delta = drag.y - event.clientY;
    if (delta !== 0 || height.value !== null) set(drag.height + delta);
  }

  function end(event: PointerEvent) {
    if (drag?.pointerId === event.pointerId) drag = null;
  }

  function reset() {
    height.value = null;
  }

  function key(event: KeyboardEvent) {
    const size = bounds.value;
    if (!size) return;
    if (event.key === 'Enter' || event.key === ' ') reset();
    else if (event.key === 'ArrowUp') set(size.current + STEP);
    else if (event.key === 'ArrowDown') set(size.current - STEP);
    else if (event.key === 'Home') set(size.min);
    else if (event.key === 'End') set(size.max);
    else return;
    event.preventDefault();
    event.stopPropagation();
  }

  return { bounds, style, start, move, end, reset, key };
}
