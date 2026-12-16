import { document } from './document';
import { HTMLInputElement, HTMLTextAreaElement } from './elements';
import { InputEvent, KeyboardEvent, type Event } from './events';
import { expose } from './host';
import { wake } from './tasks';
import type { Element } from './element';

const NOT_TYPED = /^(checkbox|radio|range|button|submit|reset|color|file|hidden)$/;
const isField = (element: unknown): element is HTMLInputElement => element instanceof HTMLInputElement && !NOT_TYPED.test(element.type);

const value = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!;

/** Past React's own setter, as it takes a value for typed only when it didn't set it. */
function type(field: HTMLInputElement, text: string) {
  if (value.get!.call(field) === text) return;
  value.set!.call(field, text);
  field.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText' }));
}

/** The focused field, as the app last heard. */
let told: HTMLInputElement | null = null;

function tellOfField(field: HTMLInputElement, showsKeyboard: boolean) {
  told = field;
  const kind = field instanceof HTMLTextAreaElement ? 'textarea' : field.inputMode || field.type;
  host.field(kind, field.value, showsKeyboard);
}

document.addEventListener('focusin', ({ target }: Event) => {
  if (isField(target)) tellOfField(target, false);
}, true);
/** Tells the app once its field isn't the focused one any more, which an event doesn't always say. */
export function checkField(): void {
  if (!told || document.activeElement === told) return;
  told = null;
  host.field(undefined, '', false);
}

expose({
  hostType(text: string) {
    const field = document.activeElement;
    if (isField(field)) type(field, text);
  },

  /** 1 unless the page prevented what the key does. */
  hostKey(key: string, keyCode: number, isDown: number, repeats: number): number {
    const code = key === ' ' ? 'Space' : /^[a-z]$/i.test(key) ? `Key${key.toUpperCase()}` : /^\d$/.test(key) ? `Digit${key}` : key;
    const about = { key, code, keyCode, which: keyCode, repeat: repeats > 0, view: globalThis };
    const event = new KeyboardEvent(isDown ? 'keydown' : 'keyup', { ...about, bubbles: true, cancelable: true, composed: true });
    event.isTrusted = true;
    wake();
    return document.activeElement.dispatchEvent(event) ? 1 : 0;
  },

  hostKeyDefault(key: string, _keyCode: number, isDown: number, repeats: number) {
    if (!isDown) return;
    const element: Element = document.activeElement;
    if (!isField(element)) {
      if (key === 'Enter' && !repeats) element.click();
      return;
    }
    if (key === 'Enter') tellOfField(element, true);
    else if (key === 'Backspace') type(element, [...element.value].slice(0, -1).join(''));
    else if (key.length === 1) type(element, element.value + key);
  },
});
