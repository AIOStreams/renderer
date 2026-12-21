import { document } from './document';
import { KeyboardEvent } from './events';
import { ALT, CONTROL, META, SHIFT, enterHandled, enterPressed, fieldKey, isField } from './fields';
import { expose } from './host';
import { wake } from './tasks';
import type { Element } from './element';

expose({
  /** 1 unless the page prevented what the key does. */
  hostKey(key: string, keyCode: number, isDown: number, repeats: number, modifiers: number): number {
    const code = key === ' ' ? 'Space' : /^[a-z]$/i.test(key) ? `Key${key.toUpperCase()}` : /^\d$/.test(key) ? `Digit${key}` : key;
    const held = { shiftKey: !!(modifiers & SHIFT), ctrlKey: !!(modifiers & CONTROL), altKey: !!(modifiers & ALT), metaKey: !!(modifiers & META) };
    const about = { key, code, keyCode, which: keyCode, repeat: repeats > 0, view: globalThis, ...held };
    const event = new KeyboardEvent(isDown ? 'keydown' : 'keyup', { ...about, bubbles: true, cancelable: true, composed: true });
    event.isTrusted = true;
    wake();
    const isEnter = key === 'Enter' && isDown && !repeats;
    if (isEnter) enterPressed();
    const result = document.activeElement.dispatchEvent(event) ? 1 : 0;
    if (isEnter) enterHandled();
    return result;
  },

  hostKeyDefault(key: string, _keyCode: number, isDown: number, repeats: number, modifiers: number) {
    if (!isDown) return;
    const element: Element = document.activeElement;
    if (isField(element)) return fieldKey(element, key, repeats, modifiers);
    if (key === 'Enter' && !repeats) element.click();
  },
});
