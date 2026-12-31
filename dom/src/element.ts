import { MouseEvent } from './events';
import { blur, canFocus, focus, isFocusable } from './focus';
import { capture, hasCapture, release } from './pointer';
import { Metric, metricOf, rectOf, scrollArgs, scrollIntoView, scrollTo, type DOMRect, type IntoViewOptions, type ScrollOptions } from './geometry';
import { parseHtml, toHtml } from './html';
import { changed, isWatched } from './mutations';
import { CSSStyleDeclaration, DATASET, DOMTokenList } from './style';
import { wake } from './tasks';
import { Node, ParentNode, nodeOf, numberOf, takeParentNode } from './tree';

export const HTML = 'http://www.w3.org/1999/xhtml';
export const SVG = 'http://www.w3.org/2000/svg';

/** Never drawn. */
const UNDRAWN = new Set(['script', 'noscript', 'meta', 'title', 'base', 'iframe', 'template', 'link']);
/** Attributes whose effect doesn't come from the attribute. */
const HANDLED = new Set(['src', 'srcset', 'style', 'loading']);

/** The root's, by what scripts call them. */
export const pseudoElements = new Map<string, Element>();

export class Element extends ParentNode {
  readonly #localName: string;
  readonly #namespaceURI: string;
  readonly attributeMap = new Map<string, string>();
  /** The name of the picture it shows. */
  picture = '';
  readonly pictureAttribute: string = 'src';
  /** Whether a ResizeObserver watches it. */
  isSizeWatched = false;
  #style?: CSSStyleDeclaration;
  #classes?: DOMTokenList;
  #dataset?: Record<string, string>;

  constructor(localName: string, namespaceURI: string) {
    super(Node.ELEMENT_NODE, namespaceURI === HTML ? localName.toUpperCase() : localName);
    [this.#localName, this.#namespaceURI] = [localName, namespaceURI];
  }

  get localName() {
    return this.#localName;
  }
  get namespaceURI() {
    return this.#namespaceURI;
  }
  get tagName() {
    return this.nodeName;
  }

  override canCopy() {
    return !UNDRAWN.has(this.localName);
  }
  override copy() {
    const { number } = this;
    host.createElement(number, this.localName, this.namespaceURI === SVG);
    for (const [name, value] of this.attributeMap) if (!this.#isHandled(name)) host.setAttribute(number, name, value);
    if (this.#style?.length) host.setAttribute(number, 'style', this.#style.cssText);
    if (this.picture) host.setAttribute(number, this.pictureAttribute, this.picture);
    if (this.isSizeWatched) host.watchSize(number, true);
  }
  protected cloneSelf(): Node {
    const clone = this.ownerDocument!.createElementNS(this.namespaceURI, this.localName);
    for (const { name, value } of this.attributes) clone.setAttribute(name, value);
    return clone;
  }

  get style(): CSSStyleDeclaration {
    return (this.#style ??= new CSSStyleDeclaration(this));
  }
  set style(text: string | CSSStyleDeclaration) {
    this.style.cssText = String(text);
  }
  get classList() {
    return (this.#classes ??= new DOMTokenList(this));
  }
  get dataset() {
    return (this.#dataset ??= new Proxy(this, DATASET) as unknown as Record<string, string>);
  }
  get className(): string {
    return this.attributeMap.get('class') ?? '';
  }
  set className(value) {
    this.setAttribute('class', value);
  }

  get attributes() {
    return this.getAttributeNames().map((name) => {
      const value = this.getAttribute(name)!;
      return { name, value, nodeName: name, nodeValue: value };
    });
  }
  getAttributeNames(): string[] {
    const names = [...this.attributeMap.keys()];
    return this.#style?.length ? [...names, 'style'] : names;
  }
  /** An HTML element's are lowercase, whatever case a script sets. */
  #nameOf(name: string) {
    return this.#namespaceURI === HTML ? name.toLowerCase() : name;
  }
  getAttribute(name: string): string | null {
    name = this.#nameOf(name);
    if (name === 'style') return this.#style?.length ? this.#style.cssText : null;
    return this.attributeMap.get(name) ?? null;
  }
  hasAttribute(name: string) {
    return this.getAttribute(name) !== null;
  }
  hasAttributes() {
    return this.getAttributeNames().length > 0;
  }
  setAttribute(name: string, value: unknown) {
    name = this.#nameOf(name);
    const text = String(value);
    if (name === 'style') return void (this.style.cssText = text);
    this.#changeAttribute(name, text);
  }
  removeAttribute(name: string) {
    name = this.#nameOf(name);
    if (name === 'style') return void (this.style.cssText = '');
    if (this.attributeMap.has(name)) this.#changeAttribute(name, null);
  }
  #isHandled(name: string) {
    return HANDLED.has(name) || name === this.pictureAttribute;
  }
  #changeAttribute(name: string, value: string | null) {
    const oldValue = this.attributeMap.get(name) ?? null;
    if (value === oldValue && name !== 'src') return;
    if (value === null) this.attributeMap.delete(name);
    else this.attributeMap.set(name, value);
    this.attributeChanged(name, value);
    if (this.number && !this.#isHandled(name)) host.setAttribute(this.number, name, value ?? undefined);
    if (isWatched()) changed(this, 'attributes', { attributeName: name, oldValue });
    wake();
  }
  protected attributeChanged(_name: string, _value: string | null): void {}
  toggleAttribute(name: string, force?: boolean) {
    const isOn = force ?? !this.hasAttribute(name);
    if (isOn) this.setAttribute(name, this.getAttribute(name) ?? '');
    else this.removeAttribute(name);
    return isOn;
  }
  getAttributeNS(_space: string | null, name: string) {
    return this.getAttribute(name);
  }
  setAttributeNS(_space: string | null, name: string, value: unknown) {
    this.setAttribute(name, value);
  }
  removeAttributeNS(_space: string | null, name: string) {
    this.removeAttribute(name);
  }

  matches(selector: string) {
    return !!numberOf(this) && host.matches(this.number, String(selector));
  }
  closest(selector: string): Element | null {
    return numberOf(this) ? (nodeOf(host.closest(this.number, String(selector))) as Element | null) : null;
  }
  get nextElementSibling(): Element | null {
    let next = this.nextSibling;
    while (next && next.nodeType !== Node.ELEMENT_NODE) next = next.nextSibling;
    return next as Element | null;
  }
  get previousElementSibling(): Element | null {
    let previous = this.previousSibling;
    while (previous && previous.nodeType !== Node.ELEMENT_NODE) previous = previous.previousSibling;
    return previous as Element | null;
  }
  insertAdjacentElement(where: string, element: Element) {
    if (where === 'beforebegin') this.before(element);
    else if (where === 'afterbegin') this.prepend(element);
    else if (where === 'beforeend') this.append(element);
    else this.after(element);
    return element;
  }
  get innerHTML(): string {
    return this.childNodes.map(toHtml).join('');
  }
  set innerHTML(text) {
    this.replaceChildren();
    parseHtml(String(text), this);
  }
  get outerHTML() {
    return toHtml(this);
  }

  getBoundingClientRect(): DOMRect {
    return rectOf(this);
  }
  getClientRects() {
    const rect = rectOf(this);
    return rect.width || rect.height ? [rect] : [];
  }
  checkVisibility() {
    return this.isConnected && host.isDisplayed(numberOf(this));
  }
  get scrollLeft() {
    return metricOf(this, Metric.ScrollLeft);
  }
  set scrollLeft(x) {
    scrollTo(this, Number(x));
  }
  get scrollTop() {
    return metricOf(this, Metric.ScrollTop);
  }
  set scrollTop(y) {
    scrollTo(this, undefined, Number(y));
  }
  get scrollWidth() {
    return Math.round(metricOf(this, Metric.ScrollWidth));
  }
  get scrollHeight() {
    return Math.round(metricOf(this, Metric.ScrollHeight));
  }
  get clientWidth() {
    return Math.round(metricOf(this, Metric.ClientWidth));
  }
  get clientHeight() {
    return Math.round(metricOf(this, Metric.ClientHeight));
  }
  readonly clientTop = 0;
  readonly clientLeft = 0;
  scrollTo(a?: number | ScrollOptions, b?: number) {
    scrollTo(this, ...scrollArgs(a, b));
  }
  scroll(a?: number | ScrollOptions, b?: number) {
    scrollTo(this, ...scrollArgs(a, b));
  }
  scrollBy(a?: number | ScrollOptions, b?: number) {
    const [x = 0, y = 0] = scrollArgs(a, b);
    scrollTo(this, this.scrollLeft + x, this.scrollTop + y);
  }
  scrollIntoView(options?: boolean | IntoViewOptions) {
    scrollIntoView(this, options);
  }
  setPointerCapture(id: number) {
    capture(this, id);
  }
  releasePointerCapture(id: number) {
    release(this, id);
  }
  hasPointerCapture(id: number) {
    return hasCapture(this, id);
  }
  requestFullscreen() {
    return Promise.reject(new TypeError('there is no fullscreen'));
  }

  get tabIndex() {
    const own = this.attributeMap.get('tabindex');
    return own !== undefined ? Number(own) : isFocusable(this) ? 0 : -1;
  }
  set tabIndex(value) {
    this.setAttribute('tabindex', value);
  }
  focus(options?: { preventScroll?: boolean }) {
    if (!canFocus(this)) return;
    focus(this);
    if (!options?.preventScroll && rectOf(this).width) scrollIntoView(this, { block: 'shown', inline: 'shown' });
  }
  blur() {
    blur(this);
  }
  click() {
    if ((this as { disabled?: boolean }).disabled) return;
    const event = new MouseEvent('click', { bubbles: true, cancelable: true, composed: true, detail: 1, view: globalThis });
    if (this.dispatchEvent(event)) this.ownerDocument!.activate(this);
  }
}

/** Properties that are another name for an attribute. */
export function reflect(Class: { prototype: Element }, names: Record<string, string>): void {
  for (const [property, name] of Object.entries(names))
    Object.defineProperty(Class.prototype, property, {
      configurable: true,
      enumerable: true,
      get(this: Element) {
        return this.getAttribute(name) ?? '';
      },
      set(this: Element, value: unknown) {
        this.setAttribute(name, value);
      },
    });
}

/** Properties that are true while an attribute is there. */
export function reflectFlags(Class: { prototype: Element }, properties: string[]): void {
  for (const property of properties) {
    const name = property.toLowerCase();
    Object.defineProperty(Class.prototype, property, {
      configurable: true,
      enumerable: true,
      get(this: Element) {
        return this.hasAttribute(name);
      },
      set(this: Element, value: unknown) {
        this.toggleAttribute(name, !!value);
      },
    });
  }
}

reflect(Element, { id: 'id', slot: 'slot', role: 'role' });
takeParentNode(Element);

export class SVGElement extends Element {
  constructor(tag = 'svg') {
    super(tag, SVG);
  }
}
