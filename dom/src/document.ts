import { Element, HTML, SVG, SVGElement } from './element';
import { CLASSES, HTMLElement, HTMLButtonElement, HTMLInputElement, type HTMLAnchorElement, type HTMLLabelElement, type HTMLScriptElement, SVGImageElement } from './elements';
import { Event, EventTarget } from './events';
import { activeElement, forgetLost } from './focus';
import { FontFaceSet } from './fonts';
import { DOMRect } from './geometry';
import { location, navigate } from './location';
import { Comment, DocumentFragment, Node, ParentNode, Text, listOf, nodeOf, placeCopy, setNumber, setPage, takeParentNode } from './tree';

export const selection = {
  rangeCount: 0,
  isCollapsed: true,
  type: 'None',
  anchorNode: null,
  focusNode: null,
  anchorOffset: 0,
  focusOffset: 0,
  removeAllRanges() {},
  addRange() {},
  toString: () => '',
};

type Filter = ((node: Node) => number) | { acceptNode(node: Node): number } | null;
export const NodeFilter = { SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_ALL: 0xffffffff, FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3 };

class TreeWalker {
  currentNode: Node;
  constructor(
    readonly root: Node,
    readonly whatToShow: number,
    readonly filter: Filter
  ) {
    this.currentNode = root;
  }
  #accept(node: Node): number {
    if (!(this.whatToShow & (1 << (node.nodeType - 1)))) return NodeFilter.FILTER_SKIP;
    const { filter } = this;
    if (!filter) return NodeFilter.FILTER_ACCEPT;
    return typeof filter === 'function' ? filter(node) : filter.acceptNode(node);
  }
  nextNode(): Node | null {
    let at: Node | null = this.currentNode;
    let verdict = NodeFilter.FILTER_SKIP;
    for (;;) {
      let next: Node | null = verdict === NodeFilter.FILTER_REJECT ? null : at.firstChild;
      while (!next) {
        if (at === this.root) return null;
        next = at!.nextSibling;
        if (!next) at = at!.parentNode;
        if (!at) return null;
      }
      at = next;
      verdict = this.#accept(at);
      if (verdict === NodeFilter.FILTER_ACCEPT) return (this.currentNode = at);
    }
  }
}

export class Document extends ParentNode {
  readyState: 'loading' | 'interactive' | 'complete' = 'loading';
  currentScript: HTMLScriptElement | null = null;
  cookie = '';
  readonly referrer = '';
  readonly compatMode = 'CSS1Compat';
  readonly characterSet = 'UTF-8';
  readonly contentType = 'text/html';
  readonly fullscreenElement = null;
  readonly pointerLockElement = null;
  readonly implementation = {};
  readonly styleSheets = [];
  readonly timeline = { currentTime: 0 };
  #fonts: FontFaceSet | null = null;

  constructor() {
    super(Node.DOCUMENT_NODE, '#document');
  }
  protected cloneSelf() {
    return new Document();
  }
  override above(event: Event): EventTarget | null {
    return event.type === 'load' ? null : (globalThis as unknown as EventTarget);
  }
  override get ownerDocument() {
    return null;
  }
  get defaultView() {
    return globalThis;
  }
  get fonts(): FontFaceSet {
    return (this.#fonts ??= new FontFaceSet());
  }
  get hidden(): boolean {
    return isHidden;
  }
  get visibilityState(): 'visible' | 'hidden' {
    return isHidden ? 'hidden' : 'visible';
  }
  get documentElement(): Element {
    return this.firstElementChild!;
  }
  get head(): Element {
    return this.documentElement.children.find((child) => child.localName === 'head')!;
  }
  get body(): Element {
    return this.documentElement.children.find((child) => child.localName === 'body')!;
  }
  get title(): string {
    return this.querySelector('title')?.textContent.trim() ?? '';
  }
  set title(value) {
    const title = this.querySelector('title') ?? this.head.appendChild(this.createElement('title'));
    title.textContent = String(value);
  }
  get scrollingElement() {
    return this.documentElement;
  }
  get location() {
    return location;
  }
  get URL() {
    return location.href;
  }
  get baseURI() {
    return location.href;
  }
  get scripts() {
    return this.querySelectorAll('script');
  }
  get activeElement(): Element {
    return activeElement() ?? this.body;
  }
  hasFocus() {
    return true;
  }
  nodeRemoved() {
    forgetLost();
  }

  createElement(tag: string): HTMLElement {
    const name = String(tag).toLowerCase();
    return new (CLASSES[name] ?? HTMLElement)(name);
  }
  createElementNS(space: string | null, tag: string): Element {
    if (space === SVG) return tag === 'image' || tag === 'feImage' ? new SVGImageElement(tag) : new SVGElement(tag);
    return space === HTML ? this.createElement(tag) : new Element(tag, space ?? '');
  }
  createTextNode(text: unknown) {
    return new Text(text);
  }
  createComment(text: unknown) {
    return new Comment(text);
  }
  createDocumentFragment() {
    return new DocumentFragment();
  }
  createEvent() {
    return new Event('');
  }
  createTreeWalker(root: Node, whatToShow = NodeFilter.SHOW_ALL, filter: Filter = null) {
    return new TreeWalker(root, whatToShow, filter);
  }
  createRange() {
    return { setStart() {}, setEnd() {}, selectNodeContents() {}, collapse() {}, getBoundingClientRect: () => new DOMRect(), getClientRects: () => [] };
  }
  getElementById(id: string) {
    return id ? this.querySelector(`[id="${String(id).replace(/["\\]/g, '\\$&')}"]`) : null;
  }
  getElementsByName(name: string) {
    return this.querySelectorAll(`[name="${name}"]`);
  }
  elementFromPoint(x: number, y: number) {
    return nodeOf(host.atPoint(x, y)) as Element | null;
  }
  elementsFromPoint(x: number, y: number) {
    const all: Element[] = [];
    for (let at = this.elementFromPoint(x, y); at; at = at.parentElement) all.push(at);
    return listOf(all);
  }
  getSelection() {
    return selection;
  }
  execCommand() {
    return false;
  }
  exitFullscreen() {
    return Promise.resolve();
  }

  /** Does what a click on an element does by itself. */
  activate(element: Element) {
    for (let at: Element | null = element; at; at = at.parentElement) {
      if (at.localName === 'a' && at.hasAttribute('href')) {
        return navigate((at as HTMLAnchorElement).href);
      }
      if (at instanceof HTMLInputElement && at.type === 'file') return at.showPicker();
      if (at instanceof HTMLInputElement && /^(checkbox|radio)$/.test(at.type)) {
        at.checked = at.type === 'radio' || !at.checked;
        at.dispatchEvent(new Event('input', { bubbles: true }));
        at.dispatchEvent(new Event('change', { bubbles: true }));
        return;
      }
      if (at instanceof HTMLButtonElement) {
        if (at.type === 'submit') at.form?.requestSubmit();
        return;
      }
      if (at.localName === 'label') {
        const { htmlFor } = at as HTMLLabelElement;
        const field = htmlFor ? this.getElementById(htmlFor) : at.querySelector('input,button,select,textarea');
        if (field && field !== element) field.click();
        return;
      }
    }
  }
}

// React decides how to hear of typing by whether the document has this.
Object.assign(Document.prototype, { oninput: null });
takeParentNode(Document);

export const document = new Document();

let isHidden = false;

export function setHidden(hidden: boolean): void {
  if (hidden === isHidden) return;
  isHidden = hidden;
  document.dispatchEvent(new Event('visibilitychange'));
}
setPage(document);

/** Joins the parsed page to the root, head and body the host starts with, its nodes 1 to 3. */
export function adoptPage(): void {
  const own = [document.documentElement, document.head, document.body];
  own.forEach((element, i) => setNumber(element, i + 1));
  for (const element of own) {
    for (const [name, value] of element.attributeMap) host.setAttribute(element.number, name, value);
    for (const child of element.childNodes) if (!child.number) placeCopy(child);
  }
}
