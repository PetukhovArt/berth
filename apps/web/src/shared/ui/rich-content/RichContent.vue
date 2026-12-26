<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, shallowRef, useTemplateRef, watch } from 'vue';
import { describeError, openUrl } from '../../api/connectors/api';
import { fsOpenExternal, fsReadBinary } from '../../api/fs';
import { VMessage } from '../kit';
import { isAbsoluteLocalLink, isRelative, loadLocalImages, loadRemoteImages, LOCAL_LINK_FRAGMENT, localTarget, resolveAgainst } from '../../lib/content/assets';
import { emojiLoaded, hasShortcode, loadEmoji } from '../../lib/content/emoji';
import { renderMath } from '../../lib/content/math';
import ImageViewer from './ImageViewer.vue';
import MermaidView from './MermaidView.vue';
import { t } from '../../lib/i18n/i18n';
import { renderRich } from '../../lib/content/render';
import { createStreamRenderer } from '../../lib/content/streamRender';

type Diagram = { key: string; el: HTMLElement; source: string };
type LocalTarget = { path: string; hash: string; line?: number; column?: number };

const MARKDOWN_LINK = /\.(?:md|markdown|mdx)$/i;
const IMAGE_LINK = /\.(?:png|jpe?g|gif|webp|svg|bmp|ico|avif)$/i;
const COPY_FEEDBACK_MS = 1500;

const props = withDefaults(
  defineProps<{
    markdown?: string;
    html?: string;
    connector?: string;
    baseUrl?: string;
    basePath?: string;
    localLinks?: boolean;
    localOpener?: (target: LocalTarget) => Promise<void>;
    variant?: 'compact' | 'document';
    breaks?: boolean;
    streaming?: boolean;
  }>(),
  { variant: 'compact', breaks: true },
);
const emit = defineEmits<{ 'open-file': [path: string, hash: string]; rendered: [] }>();

const body = useTemplateRef<HTMLElement>('body');
const diagrams = shallowRef<Diagram[]>([]);
const emojiTick = shallowRef(0);
const viewing = shallowRef<{ src: string; alt: string; origin: string | null } | null>(null);
const linkFailure = shallowRef('');
const streamRender = props.streaming ? createStreamRenderer(props.localLinks) : null;
const rendered = computed(() => {
  void emojiTick.value;
  if (streamRender && props.markdown !== undefined) return streamRender(props.markdown, props.breaks, emojiTick.value);
  return renderRich({ markdown: props.markdown, html: props.html, breaks: props.breaks, localLinks: props.localLinks });
});

function rememberTextPoint(el: HTMLElement, node: Node, offset: number): () => [Node, number] | undefined {
  if (!el.contains(node)) return () => node.isConnected ? [node, offset] : undefined;
  const prefix = document.createRange();
  prefix.selectNodeContents(el);
  prefix.setEnd(node, offset);
  const position = prefix.toString().length;
  return () => {
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    let remaining = position;
    for (let text = walker.nextNode(); text; text = walker.nextNode()) {
      const length = text.textContent?.length ?? 0;
      if (remaining <= length) return [text, remaining];
      remaining -= length;
    }
  };
}

if (props.streaming) watch(() => rendered.value.html, async () => {
  const el = body.value;
  const selection = document.getSelection();
  if (!el || !selection?.rangeCount || selection.isCollapsed || !selection.anchorNode || !selection.focusNode) return;
  const range = selection.getRangeAt(0);
  if (!range.intersectsNode(el)) return;
  const start = rememberTextPoint(el, range.startContainer, range.startOffset);
  const end = rememberTextPoint(el, range.endContainer, range.endOffset);
  const selected = range.toString();
  const forward = range.startContainer === selection.anchorNode && range.startOffset === selection.anchorOffset;
  await nextTick();
  if (body.value !== el) return;
  const first = start();
  const last = end();
  if (!first || !last) return;
  const restored = document.createRange();
  restored.setStart(...first);
  restored.setEnd(...last);
  if (restored.toString() !== selected) return;
  if (forward) selection.setBaseAndExtent(...first, ...last);
  else selection.setBaseAndExtent(...last, ...first);
});

let generation = 0;
let copyTimer: ReturnType<typeof setTimeout> | undefined;

function sync() {
  const el = body.value;
  if (!el) return;
  const current = ++generation;
  const isCurrent = () => current === generation;
  const sources = rendered.value.diagrams;
  diagrams.value = [...el.querySelectorAll<HTMLElement>('[data-rc-mermaid]')].map((target, index) => ({
    key: String(index),
    el: target,
    source: sources[Number(target.dataset.rcMermaid)] ?? '',
  }));
  if (props.basePath || props.localLinks) void loadLocalImages(el, props.basePath ?? '', isCurrent);
  else if (props.connector || props.baseUrl) void loadRemoteImages(el, props.connector, props.baseUrl, isCurrent).then(() => isCurrent() && settleImages(el));
  void renderMath(el, isCurrent);
  emit('rendered');
}

function jumpTo(id: string) {
  const el = body.value;
  if (!el || !id) return;
  const target = el.querySelector(`[id="${CSS.escape(id)}"], a[name="${CSS.escape(id)}"]`);
  target?.scrollIntoView({ block: 'start' });
}

async function copyCode(button: Element) {
  const code = button.closest('.rc-codeblock')?.querySelector('pre')?.textContent ?? '';
  const state = button instanceof HTMLElement ? button : null;
  try {
    await navigator.clipboard.writeText(code.replace(/\n$/, ''));
    if (state) state.dataset.state = 'ok';
  } catch {
    if (state) state.dataset.state = 'fail';
  }
  clearTimeout(copyTimer);
  copyTimer = setTimeout(() => {
    if (state) delete state.dataset.state;
  }, COPY_FEEDBACK_MS);
}

async function openLocal(raw: string): Promise<boolean> {
  if (!(props.localLinks && isAbsoluteLocalLink(raw)) && !(props.basePath && isRelative(raw))) return false;
  const target = localTarget(props.basePath ?? '', raw);
  if (!target) return true;
  if (props.variant === 'document' && MARKDOWN_LINK.test(target.path)) {
    emit('open-file', target.path, target.hash);
    return true;
  }
  try {
    if (IMAGE_LINK.test(target.path)) {
      const file = await fsReadBinary(target.path).catch(() => null);
      if (file?.mime.startsWith('image/')) {
        viewing.value = { src: `data:${file.mime};base64,${file.base64}`, alt: target.path.split('/').pop() ?? '', origin: null };
        return true;
      }
    }
    if (props.localOpener) await props.localOpener(target);
    else await fsOpenExternal(target.path, target.line, target.column);
  } catch (error) {
    linkFailure.value = describeError(error);
  }
  return true;
}

function isWeb(url: string | null | undefined): url is string {
  return !!url && /^https?:/i.test(url);
}

async function originOf(img: HTMLImageElement): Promise<string | null> {
  if (img.dataset.origin) return img.dataset.origin;
  const raw = img.getAttribute('src') ?? '';
  if (raw.startsWith('data:') || (props.basePath && isRelative(raw))) return null;
  return resolveAgainst(props.connector, raw, props.baseUrl);
}

async function openImage(img: HTMLImageElement) {
  const origin = await originOf(img);
  if (img.complete && img.naturalWidth > 0) {
    viewing.value = { src: img.currentSrc || img.src, alt: img.getAttribute('alt') ?? '', origin: isWeb(origin) ? origin : null };
    return;
  }
  if (isWeb(origin)) await openUrl(origin);
}

function markFailed(img: HTMLImageElement) {
  if (img.dataset.failed !== undefined || !isWeb(img.dataset.origin)) return;
  img.dataset.failed = '';
  if (!img.title) img.title = t('content.image.unavailable');
}

function settleImages(root: HTMLElement) {
  for (const img of root.querySelectorAll('img')) {
    img.dataset.settled = '';
    if (img.complete && img.naturalWidth === 0) markFailed(img);
  }
}

function onImageError(event: Event) {
  const img = event.target;
  if (img instanceof HTMLImageElement && img.dataset.settled !== undefined) markFailed(img);
}

function onImageLoad(event: Event) {
  const img = event.target;
  if (!(img instanceof HTMLImageElement) || img.dataset.failed === undefined) return;
  delete img.dataset.failed;
  if (img.title === t('content.image.unavailable')) img.removeAttribute('title');
}

async function onClick(event: MouseEvent) {
  if (!(event.target instanceof Element)) return;
  if (event.target instanceof HTMLImageElement && !event.target.closest('a[href]') && body.value?.contains(event.target)) {
    event.preventDefault();
    await openImage(event.target);
    return;
  }
  const copy = event.target.closest('.rc-copy');
  if (copy && body.value?.contains(copy)) {
    event.preventDefault();
    await copyCode(copy);
    return;
  }
  const anchor = event.target.closest('a[href]');
  if (!anchor || !body.value?.contains(anchor)) return;
  const raw = anchor.getAttribute('href') ?? '';
  event.preventDefault();
  linkFailure.value = '';
  if (raw.startsWith(LOCAL_LINK_FRAGMENT)) {
    try {
      const local = decodeURIComponent(raw.slice(LOCAL_LINK_FRAGMENT.length));
      if (isAbsoluteLocalLink(local)) await openLocal(local);
    } catch (error) {
      linkFailure.value = describeError(error);
    }
    return;
  }
  if (raw.startsWith('#')) {
    jumpTo(decodeURIComponent(raw.slice(1)));
    return;
  }
  if (await openLocal(raw)) return;
  const url = await resolveAgainst(props.connector, raw, props.baseUrl);
  if (url && /^(?:https?|mailto):/i.test(url)) await openUrl(url);
}

watch(
  () => props.markdown,
  (text) => {
    if (text && !emojiLoaded() && hasShortcode(text)) void loadEmoji().then(() => emojiTick.value++);
  },
  { immediate: true },
);
watch([rendered, () => props.connector, () => props.baseUrl, () => props.basePath], sync, { flush: 'post' });
onMounted(sync);
onBeforeUnmount(() => clearTimeout(copyTimer));
</script>

<template>
  <div class="rich-content" :data-variant="variant" data-testid="rich-content">
    <div ref="body" class="body" @click="onClick" @error.capture="onImageError" @load.capture="onImageLoad" v-html="rendered.html" />
    <VMessage v-if="linkFailure" severity="error">{{ linkFailure }}</VMessage>
    <Teleport v-for="diagram in diagrams" :key="diagram.key" :to="diagram.el">
      <MermaidView :source="diagram.source" />
    </Teleport>
    <ImageViewer v-if="viewing" :src="viewing.src" :alt="viewing.alt" :origin="viewing.origin" @close="viewing = null" @open-origin="openUrl" />
  </div>
</template>

<style scoped>
.rich-content {
  --rc-link: var(--rc-chat-link, color-mix(in srgb, var(--vr-palette-blue-500) 75%, var(--vr-color-text)));
  --rc-zebra: color-mix(in srgb, var(--vr-color-text) 4%, transparent);
  --rc-code-bg: var(--rc-chat-code-bg, color-mix(in srgb, var(--vr-color-text) 6%, transparent));
  --rc-size: var(--vr-font-size-sm);
  --rc-leading: 1.7;
  --rc-h1: 1.7em;
  --rc-h2: 1.43em;
  --rc-h3: 1.29em;
  --rc-h4: 1.14em;
  --rc-h5: 1em;
  --rc-h6: 1em;
  color: var(--rc-chat-text, var(--vr-color-text));
  font-size: var(--rc-size);
  line-height: var(--rc-leading);
  overflow-wrap: anywhere;
}

.rich-content[data-variant='document'] {
  --rc-size: var(--vr-font-size-base);
  --rc-leading: 1.6;
  --rc-h1: 2em;
  --rc-h2: 1.5em;
  --rc-h3: 1.25em;
  --rc-h4: 1em;
  --rc-h5: 0.875em;
  --rc-h6: 0.85em;
}

.body > :deep(:first-child) {
  margin-top: 0;
}

.body > :deep(:last-child) {
  margin-bottom: 0;
}

.rich-content:not([data-variant='document']) .body :deep(p),
.rich-content:not([data-variant='document']) .body :deep(ul),
.rich-content:not([data-variant='document']) .body :deep(ol),
.rich-content:not([data-variant='document']) .body :deep(dl),
.rich-content:not([data-variant='document']) .body :deep(blockquote),
.rich-content:not([data-variant='document']) .body :deep(h1),
.rich-content:not([data-variant='document']) .body :deep(h2),
.rich-content:not([data-variant='document']) .body :deep(h3),
.rich-content:not([data-variant='document']) .body :deep(h4),
.rich-content:not([data-variant='document']) .body :deep(h5),
.rich-content:not([data-variant='document']) .body :deep(h6) {
  max-width: 80ch;
}

.body :deep(p),
.body :deep(ul),
.body :deep(ol),
.body :deep(dl),
.body :deep(blockquote),
.body :deep(details),
.body :deep(.rc-table),
.body :deep(.rc-codeblock),
.body :deep(.rc-diagram),
.body :deep(.rc-alert),
.body :deep(.rc-frontmatter),
.body :deep(.rc-math[data-display='block']) {
  margin: 0 0 var(--vr-space-4);
}

.body :deep(h1),
.body :deep(h2),
.body :deep(h3),
.body :deep(h4),
.body :deep(h5),
.body :deep(h6) {
  margin: var(--vr-space-6) 0 var(--vr-space-4);
  line-height: 1.25;
  font-weight: 600;
  scroll-margin-top: var(--vr-space-4);
}

.body :deep(h1) {
  padding-bottom: 0.3em;
  border-bottom: 1px solid var(--vr-color-border);
  font-size: var(--rc-h1);
}

.body :deep(h2) {
  padding-bottom: 0.3em;
  border-bottom: 1px solid var(--vr-color-border);
  font-size: var(--rc-h2);
}

.body :deep(h3) {
  font-size: var(--rc-h3);
}

.body :deep(h4) {
  font-size: var(--rc-h4);
}

.body :deep(h5) {
  font-size: var(--rc-h5);
}

.body :deep(h6) {
  color: var(--vr-color-text-muted);
  font-size: var(--rc-h6);
}

.body :deep(.rc-anchor) {
  margin-left: 0.4em;
  color: var(--vr-color-text-muted);
  font-weight: 400;
  text-decoration: none;
  opacity: 0;
}

.body :deep(.rc-anchor::before) {
  content: '#';
}

.body :deep(h1:hover .rc-anchor),
.body :deep(h2:hover .rc-anchor),
.body :deep(h3:hover .rc-anchor),
.body :deep(h4:hover .rc-anchor),
.body :deep(h5:hover .rc-anchor),
.body :deep(h6:hover .rc-anchor),
.body :deep(.rc-anchor:focus-visible) {
  opacity: 1;
}

.body :deep(.rc-anchor:hover) {
  color: var(--rc-link);
}

@media (hover: none) {
  .body :deep(.rc-anchor) {
    opacity: 1;
  }
}

.body :deep(ul),
.body :deep(ol) {
  padding-left: 2em;
}

.body :deep(ul) {
  list-style: disc;
}

.body :deep(ul ul) {
  list-style: circle;
}

.body :deep(ul ul ul) {
  list-style: square;
}

.body :deep(ol) {
  list-style: decimal;
}

.body :deep(ol ol) {
  list-style: lower-alpha;
}

.body :deep(ol ol ol) {
  list-style: lower-roman;
}

.body :deep(li > ul),
.body :deep(li > ol) {
  margin: 0;
}

.body :deep(li + li) {
  margin-top: 0.25em;
}

.body :deep(li > p) {
  margin: 0 0 var(--vr-space-2);
}

.body :deep(li::marker) {
  color: var(--vr-color-text-muted);
}

.body :deep(dt) {
  margin-top: var(--vr-space-4);
  font-style: italic;
  font-weight: 600;
}

.body :deep(dd) {
  margin: 0 0 var(--vr-space-4);
  padding: 0 var(--vr-space-4);
}

.body :deep(.rc-task) {
  list-style: none;
}

.body :deep(.rc-task input) {
  margin: 0 0.35em 0.25em -1.4em;
  vertical-align: middle;
  accent-color: var(--rc-link);
}

.body :deep(blockquote) {
  padding: 0 1em;
  border-left: 0.25em solid var(--vr-color-border);
  color: var(--vr-color-text-muted);
}

.body :deep(blockquote > :last-child) {
  margin-bottom: 0;
}

.body :deep(blockquote > :first-child) {
  margin-top: 0;
}

.body :deep(a) {
  color: var(--rc-link);
  text-decoration: none;
}

.body :deep(a:hover) {
  text-decoration: underline;
  text-underline-offset: 2px;
}

.body :deep(hr) {
  height: 0.25em;
  margin: var(--vr-space-6) 0;
  padding: 0;
  border: 0;
  background: var(--vr-color-border);
}

.body :deep(img) {
  max-width: 100%;
  height: auto;
}

.body :deep(:not(a) > img) {
  cursor: zoom-in;
}

.body :deep(img[data-failed]) {
  padding: var(--vr-space-1) var(--vr-space-2);
  border: 1px dashed var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
  color: var(--rc-link);
  cursor: pointer;
}

.body :deep(strong) {
  font-weight: 600;
}

.body :deep(:not(pre) > code) {
  padding: 0.2em 0.4em;
  border-radius: var(--vr-radius-sm);
  background: var(--rc-code-bg);
  color: var(--rc-chat-code-text, inherit);
  font-family: var(--vr-font-mono);
  font-size: 85%;
  overflow-wrap: anywhere;
}

.body :deep(.rc-codeblock) {
  position: relative;
}

.body :deep(.rc-code) {
  margin: 0;
  padding: var(--vr-space-4);
  overflow: auto;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-md);
  background: var(--rc-code-bg);
  color: var(--rc-chat-code-text, inherit);
  font-family: var(--vr-font-mono);
  font-size: 85%;
  line-height: 1.45;
  tab-size: 4;
}

.body :deep(.rc-code code) {
  padding: 0;
  background: transparent;
  font: inherit;
  white-space: pre;
  overflow-wrap: normal;
}

.rich-content[data-variant='compact'] .body :deep(.rc-code:is([data-lang='diff'], [data-lang='patch']) code) {
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.body :deep(.rc-lang) {
  position: absolute;
  top: var(--vr-space-1);
  right: 36px;
  color: var(--vr-color-text-muted);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  line-height: 2.2;
  pointer-events: none;
  user-select: none;
}

.body :deep(.rc-copy) {
  position: absolute;
  top: var(--vr-space-1);
  right: var(--vr-space-1);
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 24px;
  height: 24px;
  padding: 0;
  color: var(--vr-color-text-muted);
  background: var(--vr-color-surface-muted);
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
  cursor: pointer;
  opacity: 0;
}

.body :deep(.rc-codeblock:hover .rc-copy),
.body :deep(.rc-copy:focus-visible),
.body :deep(.rc-copy[data-state]) {
  opacity: 1;
}

.body :deep(.rc-copy:hover) {
  color: var(--vr-color-text);
}

@media (hover: none) {
  .body :deep(.rc-copy) {
    opacity: 1;
  }
}

@media (pointer: coarse) {
  .body :deep(.rc-code) {
    padding-top: calc(var(--vr-size-touch) + var(--vr-space-2));
  }

  .body :deep(.rc-lang) {
    right: calc(var(--vr-size-touch) + var(--vr-space-2));
    max-width: calc(100% - var(--vr-size-touch) - var(--vr-space-3));
    overflow: hidden;
    line-height: var(--vr-size-touch);
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .body :deep(.rc-copy) {
    box-sizing: border-box;
    width: var(--vr-size-touch);
    height: var(--vr-size-touch);
    opacity: 1;
  }
}

.body :deep(.rc-copy-idle) {
  display: inline-flex;
}

.body :deep(.rc-copy-done) {
  display: none;
  color: var(--vr-color-success);
}

.body :deep(.rc-copy[data-state='ok'] .rc-copy-done) {
  display: inline-flex;
}

.body :deep(.rc-copy[data-state='ok'] .rc-copy-idle) {
  display: none;
}

.body :deep(.rc-copy[data-state='fail']) {
  color: var(--vr-color-danger);
}

.body :deep(.rc-table) {
  overflow-x: auto;
}

.body :deep(table) {
  width: auto;
  max-width: 100%;
  border-collapse: collapse;
  font-size: inherit;
}

.body :deep(th),
.body :deep(td) {
  padding: 6px 13px;
  border: 1px solid var(--vr-color-border);
  text-align: left;
  vertical-align: top;
  overflow-wrap: normal;
}

.body :deep(th[align='center']),
.body :deep(td[align='center']) {
  text-align: center;
}

.body :deep(th[align='right']),
.body :deep(td[align='right']) {
  text-align: right;
}

.body :deep(th) {
  background: var(--vr-color-surface-muted);
  font-weight: 600;
}

.body :deep(tbody tr:nth-child(even)) {
  background: var(--rc-zebra);
}

.body :deep(del) {
  color: var(--vr-color-text-muted);
}

.body :deep(kbd) {
  display: inline-block;
  padding: 3px 5px;
  border: 1px solid var(--vr-color-border);
  border-radius: var(--vr-radius-sm);
  background: var(--vr-color-surface-muted);
  box-shadow: inset 0 -1px 0 var(--vr-color-border);
  font-family: var(--vr-font-mono);
  font-size: var(--vr-font-size-2xs);
  line-height: 0.9;
  vertical-align: middle;
}

.body :deep(details) {
  padding: var(--vr-space-1) 0;
}

.body :deep(summary) {
  cursor: pointer;
  font-weight: 600;
}

.body :deep(details[open] > summary) {
  margin-bottom: var(--vr-space-2);
}

.body :deep(.rc-alert) {
  --rc-alert: var(--rc-link);
  padding: var(--vr-space-1) var(--vr-space-4);
  border-left: 0.25em solid var(--rc-alert);
  color: var(--vr-color-text);
}

.body :deep(.rc-alert[data-kind='tip']) {
  --rc-alert: var(--vr-color-success);
}

.body :deep(.rc-alert[data-kind='important']) {
  --rc-alert: var(--vr-palette-avatar-6);
}

.body :deep(.rc-alert[data-kind='warning']) {
  --rc-alert: var(--vr-color-conflict);
}

.body :deep(.rc-alert[data-kind='caution']) {
  --rc-alert: var(--vr-color-danger);
}

.body :deep(.rc-alert > :last-child) {
  margin-bottom: 0;
}

.body :deep(.rc-alert-title) {
  display: flex;
  align-items: center;
  gap: var(--vr-space-2);
  margin: 0 0 var(--vr-space-2);
  color: var(--rc-alert);
  font-weight: 600;
}

.body :deep(.rc-alert-title svg) {
  flex: none;
}

.body :deep(.rc-frontmatter) {
  overflow-x: auto;
}

.body :deep(.rc-frontmatter table) {
  font-size: 0.9em;
}

.body :deep(.rc-frontmatter th) {
  color: var(--vr-color-text-muted);
  font-family: var(--vr-font-mono);
  font-size: 0.9em;
  font-weight: 500;
  white-space: nowrap;
}

.body :deep(.rc-math[data-display='block']) {
  overflow: auto hidden;
  text-align: center;
}

.body :deep(.rc-math:not([data-rendered])) {
  font-family: var(--vr-font-mono);
  font-size: 0.9em;
}

.body :deep(.katex-display) {
  margin: 0;
}

.body :deep(.footnotes) {
  margin-top: var(--vr-space-6);
  padding-top: var(--vr-space-2);
  border-top: 1px solid var(--vr-color-border);
  color: var(--vr-color-text-muted);
  font-size: 0.875em;
}

.body :deep(.footnotes .sr-only) {
  position: absolute;
  width: 1px;
  height: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}

.body :deep(.footnotes ol) {
  margin-bottom: 0;
}

.body :deep(.footnotes li > p) {
  display: inline;
  margin: 0;
}

.body :deep([data-footnote-backref]) {
  margin-left: 0.3em;
}

.body :deep(sup > a) {
  padding: 0 1px;
}
</style>
