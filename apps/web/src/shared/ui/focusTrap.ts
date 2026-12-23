const FOCUSABLE = 'a[href], button:not(:disabled), input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])';
const DIALOG_SELECTOR = '[role="dialog"], .p-dialog';
const stack: HTMLElement[] = [];

export function pushFocusTrap(container: HTMLElement | null | undefined): () => void {
  if (!container) return () => {};
  const index = stack.indexOf(container);
  if (index !== -1) stack.splice(index, 1);
  stack.push(container);
  return () => {
    const current = stack.indexOf(container);
    if (current !== -1) stack.splice(current, 1);
  };
}

export function trapFocus(container: HTMLElement | null | undefined, event: KeyboardEvent): void {
  if (event.key !== 'Tab' || !container) return;
  if (stack.length > 0 && stack.at(-1) !== container) return;
  const active = document.activeElement;
  if (active instanceof Element && !container.contains(active)) {
    const dialog = active.closest(DIALOG_SELECTOR);
    if (dialog && !dialog.contains(container)) return;
  }
  const items = [...container.querySelectorAll<HTMLElement>(FOCUSABLE)].filter((el) => el.getClientRects().length > 0 && !el.closest('[inert]'));
  const first = items[0];
  const last = items.at(-1);
  if (!first || !last) {
    event.preventDefault();
    return;
  }
  if (event.shiftKey && (active === first || !container.contains(active))) {
    event.preventDefault();
    last.focus();
  } else if (!event.shiftKey && (active === last || !container.contains(active))) {
    event.preventDefault();
    first.focus();
  }
}
