import type { DirectiveBinding, ObjectDirective, VNode } from 'vue';
import Tooltip, { type TooltipOptions } from 'primevue/tooltip';

const SHOW_DELAY = 400;
const PLACED = ['top', 'bottom', 'left', 'right', 'focus'];
const NAMED = 'vrTooltipLabel';

type Value = string | false | null | undefined | TooltipOptions;
type Hook = 'created' | 'beforeMount' | 'mounted' | 'beforeUpdate' | 'updated' | 'beforeUnmount' | 'unmounted';

const HOOKS: Hook[] = ['created', 'beforeMount', 'mounted', 'beforeUpdate', 'updated', 'beforeUnmount', 'unmounted'];

const textOf = (value: Value) => (typeof value === 'string' ? value : value && typeof value === 'object' ? value.value : undefined);

let pointer: MediaQueryList | undefined;
const touch = () => typeof matchMedia === 'function' && (pointer ??= matchMedia('(pointer: coarse)')).matches;

function normalize(binding: DirectiveBinding<Value>): DirectiveBinding<Value> {
  const { value, modifiers } = binding;
  const placed = PLACED.some((name) => modifiers[name]);
  return {
    ...binding,
    modifiers: placed ? modifiers : { ...modifiers, bottom: true },
    value: typeof value === 'string' ? { value, showDelay: SHOW_DELAY, disabled: touch() } : value && typeof value === 'object' ? { showDelay: SHOW_DELAY, disabled: touch(), ...value } : value,
  };
}

function name(el: HTMLElement, value: Value) {
  const text = textOf(value);
  const own = el.getAttribute('aria-label');
  if (!text) {
    if (own !== null && own === el.dataset[NAMED]) el.removeAttribute('aria-label');
    delete el.dataset[NAMED];
    return;
  }
  if ((own !== null && own !== el.dataset[NAMED]) || el.hasAttribute('aria-labelledby') || (el.textContent ?? '').trim()) return;
  el.setAttribute('aria-label', text);
  el.dataset[NAMED] = text;
}

type TooltipBinding = { binding: DirectiveBinding<Value>; vnode: VNode; prev: VNode | null };
type Pending = Omit<TooltipBinding, 'prev'>;
const pending = new WeakMap<HTMLElement, Pending>();
const hide = (event: Event) => event.currentTarget?.dispatchEvent(new MouseEvent('mouseleave'));
const expanded = (el: HTMLElement) => el.getAttribute('aria-expanded') === 'true';

function send(hook: Hook, el: HTMLElement, { binding, vnode, prev }: TooltipBinding) {
  (Tooltip[hook] as ((...args: unknown[]) => void) | undefined)?.(el, normalize(binding), vnode, prev);
}

function initialize(el: HTMLElement, state: Pending) {
  if (!pending.delete(el)) return;
  const first = { ...state, prev: null };
  send('created', el, first);
  send('beforeMount', el, first);
  send('mounted', el, first);
  el.addEventListener('pointerdown', hide);
  el.addEventListener('click', hide);
}

function beforeInteract(event: Event) {
  const el = event.currentTarget;
  if (!(el instanceof HTMLElement)) return;
  if (expanded(el)) {
    event.stopImmediatePropagation();
    return;
  }
  const state = pending.get(el);
  if (state && textOf(state.binding.value)?.trim()) initialize(el, state);
}

function eager(binding: DirectiveBinding<Value>) {
  return binding.arg !== undefined || (binding.value !== null && typeof binding.value === 'object');
}

const forward = Object.fromEntries(
  HOOKS.map((hook) => [
    hook,
    (el: HTMLElement, binding: DirectiveBinding<Value>, vnode: VNode, prev: VNode | null) => {
      if (hook === 'created' && !eager(binding)) {
        pending.set(el, { binding, vnode });
        return;
      }

      const state = pending.get(el);
      if (state) {
        Object.assign(state, { binding, vnode });
        if (hook === 'updated' && eager(binding)) initialize(el, state);
      }

      if (!pending.has(el)) send(hook, el, { binding, vnode, prev });
      if (hook === 'mounted') {
        el.addEventListener('mouseenter', beforeInteract, true);
        el.addEventListener('focus', beforeInteract, true);
        if (!state) {
          el.addEventListener('pointerdown', hide);
          el.addEventListener('click', hide);
        }
      }
      if (hook === 'mounted' || hook === 'updated') name(el, binding.value);
      if (hook === 'updated' && expanded(el)) el.dispatchEvent(new MouseEvent('mouseleave'));
      if (hook === 'unmounted') {
        pending.delete(el);
        el.removeEventListener('pointerdown', hide);
        el.removeEventListener('click', hide);
        el.removeEventListener('mouseenter', beforeInteract, true);
        el.removeEventListener('focus', beforeInteract, true);
      }
    },
  ]),
);

export const vTooltip = forward as ObjectDirective<HTMLElement, Value>;