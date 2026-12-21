import { DOMException } from './exceptions';
import { changed, isWatched } from './mutations';
import PROPERTIES from './properties.json';
import { wake } from './tasks';
import type { Element } from './element';

const kebab = (name: string) => name.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);

const properties = new Map([['cssFloat', 'float']]);

export function propertyOf(name: string): string {
  let property = properties.get(name);
  if (!property) properties.set(name, (property = kebab(name.replace(/^(webkit|moz|ms)(?=[A-Z])/, '-$1'))));
  return property;
}

export const nameOf = (property: string) => property.replace(/-([a-z])/g, (_, c: string) => c.toUpperCase());

/** `text` in pieces, each ending with a character `isEnd` picks outside quotes and brackets. */
function cut(text: string, isEnd: (c: string, depth: number) => boolean): string[] {
  const pieces: string[] = [];
  let depth = 0;
  let quote = '';
  let from = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text[i];
    if (quote) {
      if (c === quote) quote = '';
      continue;
    }
    if (c === '"' || c === "'") quote = c;
    else if ('({['.includes(c)) depth++;
    else if (')}]'.includes(c)) depth--;
    if (!isEnd(c, depth)) continue;
    pieces.push(text.slice(from, i + 1));
    from = i + 1;
  }
  if (from < text.length) pieces.push(text.slice(from));
  return pieces;
}

/** `a: b; c: url(x;y)` as pairs. */
function parseDeclarations(text: string): [string, string][] {
  const pairs: [string, string][] = [];
  for (const piece of cut(text, (c, depth) => c === ';' && !depth)) {
    const part = piece.replace(/;$/, '');
    const colon = part.indexOf(':');
    if (colon > 0) pairs.push([part.slice(0, colon).trim(), part.slice(colon + 1).trim()]);
  }
  return pairs;
}

const rulesOf = (css: string) =>
  cut(css, (c, depth) => (c === '}' || c === ';') && !depth)
    .map((rule) => rule.trim())
    .filter(Boolean);

const IMPORTANT = /\s*!important$/;

/** An element's own style. */
export class CSSStyleDeclaration {
  readonly values = new Map<string, string>();
  readonly #element: Element;
  constructor(element: Element) {
    this.#element = element;
  }
  get length() {
    return this.values.size;
  }
  item(index: number) {
    return [...this.values.keys()][index] ?? '';
  }
  get cssText() {
    return [...this.values].map(([name, value]) => `${name}: ${value};`).join(' ');
  }
  set cssText(text: string) {
    this.values.clear();
    for (const [name, value] of parseDeclarations(String(text))) this.values.set(name, value);
    if (this.#element.number) host.setAttribute(this.#element.number, 'style', this.cssText || undefined);
    this.#changed();
  }
  getPropertyValue(name: string) {
    return (this.values.get(name) ?? '').replace(IMPORTANT, '');
  }
  getPropertyPriority(name: string) {
    return IMPORTANT.test(this.values.get(name) ?? '') ? 'important' : '';
  }
  setProperty(name: string, value: unknown, priority?: string) {
    if (value === null || value === undefined || value === '') return void this.removeProperty(name);
    const text = String(value).trim() + (priority ? ' !important' : '');
    if (this.values.get(name) === text) return;
    this.values.set(name, text);
    const { number } = this.#element;
    if (number && priority) host.setAttribute(number, 'style', this.cssText);
    else if (number) host.setStyle(number, name, text);
    this.#changed();
  }
  removeProperty(name: string) {
    const was = this.values.get(name) ?? '';
    if (!this.values.delete(name)) return '';
    if (this.#element.number) host.setStyle(this.#element.number, name);
    this.#changed();
    return was;
  }
  #changed() {
    if (isWatched()) changed(this.#element, 'attributes', { attributeName: 'style' });
    wake();
  }
}

export class CSSStyleSheet {
  readonly ownerNode: Element;
  #text = '';
  #rules: string[] = [];
  constructor(owner: Element) {
    this.ownerNode = owner;
  }
  get cssRules() {
    return this.#current().map((cssText) => ({ cssText }));
  }
  insertRule(rule: string, index = 0) {
    const rules = this.#current();
    if (index > rules.length) throw new DOMException(`There is no rule ${index}.`, 'IndexSizeError');
    rules.splice(index, 0, String(rule).trim());
    this.#tell();
    return index;
  }
  deleteRule(index: number) {
    const rules = this.#current();
    if (index >= rules.length) throw new DOMException(`There is no rule ${index}.`, 'IndexSizeError');
    rules.splice(index, 1);
    this.#tell();
  }
  /** Made again from the element's text once that changes. */
  #current() {
    const text = this.ownerNode.textContent ?? '';
    if (text !== this.#text) [this.#text, this.#rules] = [text, rulesOf(text)];
    return this.#rules;
  }
  #tell() {
    if (this.ownerNode.number) host.setRules(this.ownerNode.number, this.#rules.join('\n'));
    wake();
  }
}

for (const name of [...PROPERTIES, 'cssFloat']) {
  const property = propertyOf(name);
  Object.defineProperty(CSSStyleDeclaration.prototype, name, {
    configurable: true,
    enumerable: true,
    get(this: CSSStyleDeclaration) {
      return this.getPropertyValue(property);
    },
    set(this: CSSStyleDeclaration, value: unknown) {
      this.setProperty(property, value);
    },
  });
}

export class DOMTokenList {
  readonly #element: Element;
  constructor(element: Element) {
    this.#element = element;
  }
  get value() {
    return this.#element.className;
  }
  set value(value: string) {
    if (value !== this.value) this.#element.className = value;
  }
  get #names() {
    return this.value.split(/\s+/).filter(Boolean);
  }
  get length() {
    return this.#names.length;
  }
  item(index: number) {
    return this.#names[index] ?? null;
  }
  contains(name: string) {
    return this.#names.includes(name);
  }
  add(...names: string[]) {
    this.value = [...new Set([...this.#names, ...names])].join(' ');
  }
  remove(...names: string[]) {
    this.value = this.#names.filter((name) => !names.includes(name)).join(' ');
  }
  toggle(name: string, force?: boolean) {
    const isOn = force ?? !this.contains(name);
    if (isOn) this.add(name);
    else this.remove(name);
    return isOn;
  }
  replace(old: string, name: string) {
    if (!this.contains(old)) return false;
    this.value = this.#names.map((n) => (n === old ? name : n)).join(' ');
    return true;
  }
  forEach(f: (name: string, index: number) => void) {
    this.#names.forEach((name, i) => f(name, i));
  }
  [Symbol.iterator]() {
    return this.#names[Symbol.iterator]();
  }
  toString() {
    return this.value;
  }
}

const dataName = (name: string | symbol) => `data-${kebab(String(name))}`;

export const DATASET: ProxyHandler<Element> = {
  get: (element, name) => (typeof name === 'string' ? (element.getAttribute(dataName(name)) ?? undefined) : undefined),
  set: (element, name, value) => {
    element.setAttribute(dataName(name), value);
    return true;
  },
  has: (element, name) => element.hasAttribute(dataName(name)),
  deleteProperty: (element, name) => {
    element.removeAttribute(dataName(name));
    return true;
  },
  ownKeys: (element) =>
    element
      .getAttributeNames()
      .filter((name) => name.startsWith('data-'))
      .map((name) => name.slice(5).replace(/-([a-z])/g, (_, c: string) => c.toUpperCase())),
  getOwnPropertyDescriptor: (element, name) => ({ value: element.getAttribute(dataName(name)) ?? undefined, enumerable: true, configurable: true, writable: true }),
};
