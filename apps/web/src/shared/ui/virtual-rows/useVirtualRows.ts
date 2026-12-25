import { computed, nextTick, onBeforeUnmount, shallowRef, triggerRef, watch, type Ref } from 'vue';
import { rowLayout } from './rowLayout';

type ReadingOffset = number | ((row: HTMLElement) => number);
const offsetOf = (offset: ReadingOffset, row: HTMLElement) => typeof offset === 'number' ? offset : offset(row);

interface Options<T> {
  root: Readonly<Ref<HTMLElement | null>>;
  viewport?: (root: HTMLElement) => HTMLElement | null;
  items: Readonly<Ref<readonly T[]>>;
  key: (item: T) => string;
  estimate: (item: T) => number;
  pinned?: () => readonly (string | null | undefined)[];
  all?: () => boolean;
  stickToEnd?: () => boolean;
  gap?: number;
}

function scrollParent(root: HTMLElement) {
  for (let el: HTMLElement | null = root; el; el = el.parentElement) {
    if (/^(auto|scroll|overlay)$/.test(getComputedStyle(el).overflowY)) return el;
  }
  return document.scrollingElement as HTMLElement;
}

export function useVirtualRows<T>(opts: Options<T>) {
  const elements = new Map<string, HTMLElement>();
  const elementKeys = new WeakMap<Element, string>();
  const sizes = shallowRef(new Map<string, number>());
  const top = shallowRef<number>();
  const height = shallowRef(640);
  const focused = shallowRef<string>();
  const dragged = shallowRef<string>();
  const selection = shallowRef<readonly [string | undefined, string | undefined]>();
  const target = shallowRef<string>();
  let box: HTMLElement | undefined;
  let width = 0;
  let revealId = 0;
  let reading: { key: string; scroll: number; offset?: ReadingOffset } | undefined;
  let cleanup: (() => void) | undefined;

  const layout = computed(() => rowLayout(opts.items.value, opts.key, (key, row) => sizes.value.get(key) ?? opts.estimate(row), opts.gap ?? 0));
  const active = computed(() => opts.items.value.length > 40 && !opts.all?.());
  const stickToEnd = () => !selection.value && opts.stickToEnd?.();
  const startsAtEnd = stickToEnd();

  function sync() {
    const root = opts.root.value;
    if (!box || !root || !box.clientHeight) return;
    if (reading && Math.abs(reading.scroll - box.scrollTop) > 1) reading = undefined;
    height.value = box.clientHeight;
    top.value = root === box ? box.scrollTop : (box === document.scrollingElement ? 0 : box.getBoundingClientRect().top + box.clientTop) - root.getBoundingClientRect().top;
  }

  const windowRows = computed(() => {
    const { starts, keys, byKey, at, total } = layout.value;
    const items = opts.items.value;
    const indices = new Set<number>();
    const overscan = Math.max(160, height.value * 0.6);
    const endOffset = Math.max(0, total - height.value);
    const offset = Math.min(top.value ?? (startsAtEnd ? endOffset : 0), endOffset);
    const start = active.value ? at(offset - overscan) : 0;
    const end = active.value ? Math.min(items.length, at(offset + height.value + overscan) + 1) : items.length;
    for (let i = start; i < end; i++) indices.add(i);
    if (active.value) {
      if (selection.value) {
        const [from, to] = selection.value;
        const first = from === undefined ? 0 : byKey.get(from);
        const last = to === undefined ? items.length - 1 : byKey.get(to);
        if (first !== undefined && last !== undefined) {
          for (let i = first; i <= last; i++) indices.add(i);
        }
      }
      for (const key of [focused.value, dragged.value, target.value, ...(opts.pinned?.() ?? [])]) {
        const i = key == null ? undefined : byKey.get(key);
        if (i !== undefined) indices.add(i);
      }
    }
    let previousEnd = 0;
    const entries = Array.from(indices).sort((a, b) => a - b).map(index => {
      const before = starts[index]! - previousEnd;
      previousEnd = starts[index + 1]!;
      return { index, key: keys[index]!, item: items[index]!, before };
    });
    return { entries, tail: total - previousEnd };
  });

  watch(layout, (next, prev) => {
    for (const key of sizes.value.keys()) if (!next.byKey.has(key)) sizes.value.delete(key);
    if (!box || target.value !== undefined) return;
    const stick = stickToEnd();
    const anchor = reading && Math.abs(box.scrollTop - reading.scroll) <= 1 ? reading : undefined;
    const held = anchor && prev.byKey.get(anchor.key);
    const offset = top.value ?? 0;
    const i = held ?? prev.at(offset);
    const key = prev.keys[i];
    const j = key !== undefined ? next.byKey.get(key) : undefined;
    const delta = j !== undefined ? next.starts[j]! - prev.starts[i]! : 0;
    if (!stick && ((anchor?.offset === undefined && !delta) || offset + height.value <= 0)) return;
    if (!box.clientHeight) return;
    const origin = box.scrollTop;
    void nextTick(() => {
      if (!box || target.value !== undefined || Math.abs(box.scrollTop - origin) > 1) return;
      const node = anchor?.offset !== undefined && key !== undefined ? elements.get(key) : undefined;
      const correction = node && anchor?.offset !== undefined ? node.getBoundingClientRect().top - box.getBoundingClientRect().top - offsetOf(anchor.offset, node) : delta;
      box.scrollTop = stick && stickToEnd() ? box.scrollHeight : origin + correction;
      reading = !stick && key !== undefined ? { key, scroll: box.scrollTop, offset: anchor?.offset } : undefined;
      sync();
    });
  });

  const rowObserver = new ResizeObserver(changes => {
    let changed = false;
    for (const entry of changes) {
      const key = elementKeys.get(entry.target);
      const h = entry.borderBoxSize[0]?.blockSize ?? entry.target.getBoundingClientRect().height;
      if (key !== undefined && elements.get(key) === entry.target && h > 0 && sizes.value.get(key) !== h) {
        sizes.value.set(key, h);
        changed = true;
      }
    }
    if (changed) triggerRef(sizes);
  });

  function measure(key: string, value: unknown) {
    const old = elements.get(key);
    if (old === value) return;
    if (old) {
      rowObserver.unobserve(old);
      elements.delete(key);
      elementKeys.delete(old);
    }
    if (value instanceof HTMLElement) {
      elements.set(key, value);
      elementKeys.set(value, key);
      rowObserver.observe(value, { box: 'border-box' });
    }
  }

  function keyAt(node: EventTarget | null) {
    for (let el = node instanceof Node ? node : null; el && el !== opts.root.value; el = el.parentNode) {
      if (el instanceof Element && elementKeys.has(el)) return elementKeys.get(el);
    }
  }

  watch(opts.root, root => {
    cleanup?.();
    if (!root) return;
    box = opts.viewport?.(root) ?? scrollParent(root);
    const events = new AbortController();
    const options = { signal: events.signal, passive: true };
    const scrollTarget = box === document.scrollingElement ? window : box;
    scrollTarget.addEventListener('scroll', sync, options);
    root.addEventListener('focusin', e => { focused.value = keyAt(e.target); }, options);
    root.addEventListener('focusout', e => { focused.value = keyAt(e.relatedTarget); }, options);
    root.addEventListener('dragstart', e => { dragged.value = keyAt(e.target); }, options);
    document.addEventListener('dragend', () => { dragged.value = undefined; }, options);
    document.addEventListener('selectionchange', () => {
      const current = document.getSelection();
      const range = current?.rangeCount && !current.isCollapsed ? current.getRangeAt(0) : undefined;
      if (!range?.intersectsNode(root)) {
        selection.value = undefined;
        return;
      }
      const from = keyAt(range.startContainer);
      const to = keyAt(range.endContainer);
      if (!selection.value || from !== selection.value[0] || to !== selection.value[1]) selection.value = [from, to];
    }, options);
    const viewport = new ResizeObserver(() => {
      const w = root.clientWidth;
      if (w && width && w !== width) {
        sizes.value.clear();
        for (const [key, el] of elements) {
          const h = el.getBoundingClientRect().height;
          if (h > 0) sizes.value.set(key, h);
        }
        triggerRef(sizes);
      }
      if (w) width = w;
      if (box?.clientHeight && target.value === undefined && (stickToEnd() || top.value === undefined && startsAtEnd && active.value)) box.scrollTop = box.scrollHeight;
      sync();
    });
    viewport.observe(root);
    if (root !== box) viewport.observe(box);
    cleanup = () => {
      events.abort();
      selection.value = undefined;
      viewport.disconnect();
      box = undefined;
    };
  }, { flush: 'post', immediate: true });

  async function reveal(key: string, align: ScrollLogicalPosition = 'nearest', followLayout = false) {
    const request = ++revealId;
    reading = undefined;
    if (align === 'nearest' && active.value && top.value !== undefined && elements.has(key)) {
      const index = layout.value.byKey.get(key);
      const size = sizes.value.get(key);
      if (index !== undefined && size !== undefined) {
        const start = layout.value.starts[index]! - top.value;
        const end = start + size - height.value;
        if (start >= 0 && end <= 0) {
          target.value = undefined;
          return true;
        }
      }
    }
    target.value = key;
    await nextTick();
    if (followLayout) await new Promise<void>(resolve => requestAnimationFrame(() => resolve()));
    if (request !== revealId) return false;
    const node = elements.get(key);
    if (node && box && box.clientHeight) {
      const rect = node.getBoundingClientRect();
      const start = rect.top - (box === document.scrollingElement ? 0 : box.getBoundingClientRect().top + box.clientTop);
      const end = start + rect.height - box.clientHeight;
      const delta = align === 'center' ? (start + end) / 2 : align === 'end' ? end : align === 'start' ? start : start < 0 && end < 0 ? Math.max(start, end) : start > 0 && end > 0 ? Math.min(start, end) : 0;
      if (delta) {
        box.scrollTop += delta;
        sync();
      }
    }
    target.value = undefined;
    return !!node;
  }

  async function hold(key: string, offset: ReadingOffset, stillCurrent: () => boolean) {
    const request = ++revealId;
    target.value = key;
    let restored = false;
    let stable = 0;
    for (let frame = 0; frame < 8 && stable < 2; frame++) {
      if (frame > 0) await new Promise<void>((done) => requestAnimationFrame(() => done()));
      await nextTick();
      if (request !== revealId) return false;
      const node = elements.get(key);
      if (!node || !box || !box.clientHeight || !stillCurrent()) break;
      const start = node.getBoundingClientRect().top - box.getBoundingClientRect().top;
      const delta = start - offsetOf(offset, node);
      if (Math.abs(delta) > 0.5) {
        box.scrollTop += delta;
        stable = 0;
      } else {
        stable++;
      }
      reading = { key, scroll: box.scrollTop, offset };
      sync();
      restored = true;
    }
    target.value = undefined;
    return restored;
  }

  onBeforeUnmount(() => {
    cleanup?.();
    rowObserver.disconnect();
    revealId++;
  });

  return { entries: computed(() => windowRows.value.entries), tail: computed(() => windowRows.value.tail), active, hasSelection: computed(() => selection.value !== undefined), measure, reveal, hold };
}
