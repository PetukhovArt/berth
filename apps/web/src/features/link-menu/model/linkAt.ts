import { LOCAL_LINK_FRAGMENT } from '../../../shared/lib/content/assets';
import type { LinkOps, MenuLink } from './types';

const LINK_SELECTOR = '[data-link-target], .rich-content a[href]';

type LocalLink = Extract<MenuLink, { kind: 'local' }>;

function elementOf(node: Node | EventTarget | null): Element | null {
  if (node instanceof Element) return node;
  return node instanceof Node ? node.parentElement : null;
}

function parseTargetAttribute(value: string, parse: LinkOps['parse']): MenuLink | null {
  if (!value.startsWith('{')) return parse(value);
  try {
    const parsed: unknown = JSON.parse(value);
    if (typeof parsed !== 'object' || parsed === null || !('kind' in parsed)) return null;
    return parsed as MenuLink;
  } catch {
    return null;
  }
}

function targetOf(link: Element, parse: LinkOps['parse']): MenuLink | null {
  const attribute = link.getAttribute('data-link-target');
  if (attribute) return parseTargetAttribute(attribute, parse);
  const path = link.getAttribute('data-link-path');
  if (path) return parse(path);
  const href = link.getAttribute('href') ?? '';
  if (href.startsWith('#') && !href.startsWith(LOCAL_LINK_FRAGMENT)) return null;
  return parse(href);
}

export function linkAt(node: Node | EventTarget | null, root: HTMLElement, parse: LinkOps['parse']): MenuLink | null {
  const link = elementOf(node)?.closest(LINK_SELECTOR);
  return link && root.contains(link) ? targetOf(link, parse) : null;
}

export function selectedLocalLink(selection: Selection | null, root: HTMLElement, parse: LinkOps['parse']): LocalLink | null {
  if (!selection || selection.rangeCount !== 1 || selection.isCollapsed) return null;
  const range = selection.getRangeAt(0);
  const inside = linkAt(range.commonAncestorContainer, root, parse);
  if (inside) return inside.kind === 'local' ? inside : null;
  const scope = elementOf(range.commonAncestorContainer);
  if (!scope || !root.contains(scope)) return null;
  const links = [...scope.querySelectorAll(LINK_SELECTOR)].filter((link) => range.intersectsNode(link));
  const only = links.length === 1 ? links[0] : undefined;
  if (!only || selection.toString().trim() !== only.textContent?.trim()) return null;
  const target = targetOf(only, parse);
  return target?.kind === 'local' ? target : null;
}
