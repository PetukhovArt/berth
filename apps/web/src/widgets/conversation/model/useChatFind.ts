import { nextTick, onBeforeUnmount, shallowRef, watch, type Ref } from 'vue';
import { describeError } from '../../../entities/session';
import { findOccurrences, stepFindIndex } from '../../../shared/lib/textFind';

const ALL = 'chat-find';
const CURRENT = 'chat-find-current';
const SEARCH_DELAY_MS = 140;

function clearHighlights() {
  if (typeof CSS === 'undefined' || !CSS.highlights) return;
  CSS.highlights.delete(ALL);
  CSS.highlights.delete(CURRENT);
}

type FullFind = {
  search: (query: string, cancelled: () => boolean) => Promise<string[]>;
  reveal: (key: string, query: string, cancelled: () => boolean) => Promise<void>;
  change: () => number;
};

export function useChatFind(scroller: Ref<HTMLElement | null>, content: () => unknown, active: () => boolean, full?: FullFind) {
  const open = shallowRef(false);
  const query = shallowRef('');
  const index = shallowRef(0);
  const total = shallowRef(0);
  const searching = shallowRef(false);
  const error = shallowRef<string | null>(null);
  let ranges: Range[] = [];
  let matches: string[] = [];
  let queryVersion = 0;
  let revealVersion = 0;
  let deferred = false;
  let timer: ReturnType<typeof setTimeout> | undefined;

  function scan() {
    if (!active() || full) return;
    ranges = [];
    const root = scroller.value;
    if (open.value && root && query.value) {
      const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT, {
        acceptNode: (node) => node.parentElement?.closest('[data-key]') ? NodeFilter.FILTER_ACCEPT : NodeFilter.FILTER_REJECT,
      });
      for (let node = walker.nextNode(); node; node = walker.nextNode()) {
        for (const at of findOccurrences(node.textContent ?? '', query.value)) {
          const range = document.createRange();
          range.setStart(node, at);
          range.setEnd(node, at + query.value.length);
          ranges.push(range);
        }
      }
    }
    total.value = ranges.length;
    index.value = Math.min(index.value, Math.max(ranges.length - 1, 0));
    paint(false);
  }

  function paint(reveal: boolean) {
    if (!active()) return;
    clearHighlights();
    if (!ranges.length || typeof Highlight === 'undefined') return;
    const current = ranges[index.value];
    CSS.highlights.set(ALL, new Highlight(...ranges));
    if (!current) return;
    CSS.highlights.set(CURRENT, new Highlight(current));
    if (reveal) current.startContainer.parentElement?.scrollIntoView({ block: 'center' });
  }

  async function reveal() {
    if (!full) return paint(true);
    const id = ++revealVersion;
    const key = matches[index.value];
    if (key === undefined) return;
    const cancelled = () => id !== revealVersion || !open.value || !active();
    try {
      await full.reveal(key, query.value, cancelled);
      if (!cancelled()) scan();
    } catch (e) {
      if (!cancelled()) error.value = describeError(e);
    }
  }

  function step(delta: number) {
    index.value = stepFindIndex(index.value, total.value, delta);
    void reveal();
  }

  async function show() {
    open.value = true;
    await nextTick();
    scan();
  }

  function hide() {
    open.value = false;
    query.value = '';
    index.value = 0;
    if (active()) clearHighlights();
    scan();
  }

  function restart() {
    clearTimeout(timer);
    const version = ++queryVersion;
    revealVersion++;
    if (full && !active()) {
      deferred = open.value && !!query.value.trim();
      searching.value = false;
      return;
    }
    deferred = false;
    if (active()) clearHighlights();
    index.value = 0;
    error.value = null;
    scan();
    if (!full) {
      paint(true);
      return;
    }
    matches = [];
    total.value = 0;
    searching.value = Boolean(active() && open.value && query.value.trim());
    if (!searching.value) return;
    const text = query.value;
    timer = setTimeout(async () => {
      const cancelled = () => version !== queryVersion;
      try {
        const found = await full.search(text, cancelled);
        if (!cancelled()) {
          matches = found;
          total.value = found.length;
          void reveal();
        }
      } catch (e) {
        if (!cancelled()) error.value = describeError(e);
      } finally {
        if (!cancelled()) searching.value = false;
      }
    }, SEARCH_DELAY_MS);
  }

  watch([query, () => full?.change()], restart);
  if (full) watch(active, (shown) => {
    if (shown ? deferred : searching.value) restart();
    else if (!shown) revealVersion++;
  });
  else watch([content, active], () => open.value && void nextTick(scan), { flush: 'post' });
  onBeforeUnmount(() => {
    queryVersion++;
    revealVersion++;
    clearTimeout(timer);
    if (active()) clearHighlights();
  });

  return { open, query, index, total, searching, error, step, show, hide };
}
