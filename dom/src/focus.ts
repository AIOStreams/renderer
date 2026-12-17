import { FocusEvent } from './events';
import { wake } from './tasks';
import { numberOf } from './tree';
import type { Element } from './element';

const FOCUSABLE = new Set(['button', 'input', 'select', 'textarea', 'summary']);

let active: Element | null = null;

export const activeElement = () => active;

export function isFocusable(element: Element): boolean {
  if (!element.isConnected || element.hasAttribute('disabled') || element.closest('[inert]')) return false;
  if (element.hasAttribute('tabindex') || FOCUSABLE.has(element.localName)) return true;
  if (element.localName === 'a') return element.hasAttribute('href');
  return ['', 'true'].includes(element.getAttribute('contenteditable') ?? 'false');
}

export function canFocus(element: Element): boolean {
  if (!isFocusable(element)) return false;
  const node = numberOf(element);
  return host.isDisplayed(node) && host.computedStyle(node, 'visibility') === 'visible';
}

export function focus(element: Element | null): void {
  const last = active;
  if (last === element) return;
  active = element;
  host.setFocus(element?.number ?? 0);
  const tell = (to: Element, type: string, other: Element | null) =>
    to.dispatchEvent(new FocusEvent(type, { relatedTarget: other, bubbles: type.startsWith('focusi') || type === 'focusout', composed: true }));
  if (last?.isConnected) {
    tell(last, 'blur', element);
    tell(last, 'focusout', element);
  }
  if (element && active === element) {
    tell(element, 'focus', last);
    tell(element, 'focusin', last);
  }
  wake();
}

export function blur(element: Element): void {
  if (active === element) focus(null);
}

/** Forgets an active element that has left the document, which tells nobody. */
export function forgetLost(): void {
  if (!active || active.isConnected) return;
  active = null;
  host.setFocus(0);
}

/** Takes focus from an element that can't have it any more. */
export function checkFocus(): void {
  if (active && !canFocus(active)) focus(null);
}
