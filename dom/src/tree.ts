/*
 * Nodes in the document have a copy with the host, by number, which every change goes straight to and
 * which answers for selectors, styles and layout. Others get one only when something asks about them.
 */
import { DOMException } from './exceptions';
import { EventTarget, type Event } from './events';
import { changed, isWatched } from './mutations';
import { wake } from './tasks';
import type { Document } from './document';
import type { Element } from './element';

const byNumber = new Map<number, Node>();
let lastNumber = 3;
/** Nodes with a copy that isn't in the document, or wasn't, since the last frame. */
const strays = new Set<Node>();

let page: Document;
export function setPage(document: Document): void {
  page = document;
}

export function nodeOf(number: number): Node | null {
  return byNumber.get(number) ?? null;
}

/** Gives a node the number its copy has. */
export function setNumber(node: Node, number: number): void {
  node.number = number;
  byNumber.set(number, node);
}

/** Makes a node's copy and those of everything in it. False for what the host never sees. */
function copy(node: Node): boolean {
  if (node.number) return true;
  if (!node.canCopy()) return false;
  setNumber(node, ++lastNumber);
  node.copy();
  for (let child = node.firstChild; child; child = child.nextSibling) if (copy(child)) host.insert(node.number, child.number, 0);
  return true;
}

/** The number of a node's copy, made on the spot for one outside the document. */
export function numberOf(node: Node): number {
  if (node.number) return node.number;
  let top = node;
  while (top.parentNode && top.parentNode.nodeType !== Node.DOCUMENT_FRAGMENT_NODE) top = top.parentNode;
  if (top !== page && copy(top)) strays.add(top);
  return node.number;
}

export function placeCopy(node: Node): void {
  const parent = node.parentNode;
  if (!parent?.number || !copy(node)) return;
  let next = node.nextSibling;
  while (next && !next.number) next = next.nextSibling;
  host.insert(parent.number, node.number, next?.number ?? 0);
}

function removeCopy(node: Node) {
  if (!node.number) return;
  host.remove(node.number);
  strays.add(node);
}

/** Drops the copies of nodes that aren't in the document any more. */
export function dropStrays(): void {
  for (const node of strays) if (node.number && !node.parentNode?.number) dropCopy(node);
  strays.clear();
}

function dropCopy(node: Node) {
  host.forget(node.number);
  clearNumbers(node);
}

/** Puts a node over the page for the host alone, so that scripts don't find it there. */
export function overlay(node: Node): void {
  copy(node);
  host.insert(page.documentElement.number, node.number, 0);
}

export function removeOverlay(node: Node): void {
  host.remove(node.number);
  dropCopy(node);
}

function clearNumbers(node: Node) {
  if (node.number) byNumber.delete(node.number);
  node.number = 0;
  for (let child = node.firstChild; child; child = child.nextSibling) clearNumbers(child);
}

export type NodeList<T = Node> = T[] & { item(index: number): T | null };
export function listOf<T>(nodes: T[]): NodeList<T> {
  return Object.assign(nodes, { item: (index: number) => nodes[index] ?? null });
}

const toNode = (value: Node | string) => (value instanceof Node ? value : page.createTextNode(String(value)));

export abstract class Node extends EventTarget {
  static readonly ELEMENT_NODE = 1;
  static readonly TEXT_NODE = 3;
  static readonly COMMENT_NODE = 8;
  static readonly DOCUMENT_NODE = 9;
  static readonly DOCUMENT_FRAGMENT_NODE = 11;
  static readonly DOCUMENT_POSITION_DISCONNECTED = 1;
  static readonly DOCUMENT_POSITION_PRECEDING = 2;
  static readonly DOCUMENT_POSITION_FOLLOWING = 4;
  static readonly DOCUMENT_POSITION_CONTAINS = 8;
  static readonly DOCUMENT_POSITION_CONTAINED_BY = 16;

  number = 0;
  readonly #type: number;
  readonly #name: string;
  #parent: Node | null = null;
  #first: Node | null = null;
  #last: Node | null = null;
  #next: Node | null = null;
  #previous: Node | null = null;

  constructor(type: number, name: string) {
    super();
    [this.#type, this.#name] = [type, name];
  }

  // Getters on the prototype, as libraries take a browser's own from there.
  get nodeType() {
    return this.#type;
  }
  get nodeName() {
    return this.#name;
  }
  get parentNode() {
    return this.#parent;
  }
  get firstChild() {
    return this.#first;
  }
  get lastChild() {
    return this.#last;
  }
  get nextSibling() {
    return this.#next;
  }
  get previousSibling() {
    return this.#previous;
  }

  canCopy(): boolean {
    return false;
  }
  /** Tells the host of the node itself. */
  copy(): void {}
  protected abstract cloneSelf(): Node;
  /** Called once it is in its parent, whether or not that is in the document. */
  inserted(): void {}

  override above(_event: Event): EventTarget | null {
    return this.parentNode;
  }
  get ownerDocument(): Document | null {
    return page;
  }
  get parentElement(): Element | null {
    return this.parentNode?.nodeType === Node.ELEMENT_NODE ? (this.parentNode as Element) : null;
  }
  get childNodes(): NodeList {
    const all: Node[] = [];
    for (let child = this.firstChild; child; child = child.nextSibling) all.push(child);
    return listOf(all);
  }
  get isConnected(): boolean {
    return this.getRootNode() === page;
  }
  get nodeValue(): string | null {
    return null;
  }
  set nodeValue(_value) {}
  hasChildNodes() {
    return !!this.firstChild;
  }
  getRootNode(): Node {
    let top: Node = this;
    while (top.parentNode) top = top.parentNode;
    return top;
  }
  contains(node: Node | null): boolean {
    for (; node; node = node.parentNode) if (node === this) return true;
    return false;
  }

  appendChild<T extends Node>(node: T): T {
    return this.insertBefore(node, null);
  }
  insertBefore<T extends Node>(node: T, before: Node | null): T {
    if (node.nodeType === Node.DOCUMENT_FRAGMENT_NODE) {
      for (const child of node.childNodes) this.insertBefore(child, before);
      return node;
    }
    const next = before === node ? node.nextSibling : (before ?? null);
    // Within the document a move is one change, as the host takes the node from wherever it was.
    if (node.parentNode) node.parentNode.unlink(node);
    const previous = next ? next.previousSibling : this.lastChild;
    node.#parent = this;
    node.#previous = previous;
    node.#next = next;
    if (previous) previous.#next = node;
    else this.#first = node;
    if (next) next.#previous = node;
    else this.#last = node;
    if (this.number) placeCopy(node);
    else if (node.number) removeCopy(node);
    if (isWatched()) changed(this, 'childList', { addedNodes: [node], previousSibling: previous, nextSibling: next });
    node.inserted();
    wake();
    return node;
  }
  private unlink(node: Node) {
    const { previousSibling, nextSibling } = node;
    if (previousSibling) previousSibling.#next = nextSibling;
    else this.#first = nextSibling;
    if (nextSibling) nextSibling.#previous = previousSibling;
    else this.#last = previousSibling;
    node.#parent = node.#previous = node.#next = null;
    if (isWatched()) changed(this, 'childList', { removedNodes: [node], previousSibling, nextSibling });
  }
  removeChild<T extends Node>(node: T): T {
    if (node.parentNode !== this) throw new DOMException('The node to be removed is not a child of this node.', 'NotFoundError');
    this.unlink(node);
    removeCopy(node);
    page.nodeRemoved();
    wake();
    return node;
  }
  replaceChild<T extends Node>(node: Node, old: T): T {
    this.insertBefore(node, old);
    return this.removeChild(old);
  }
  remove() {
    this.parentNode?.removeChild(this);
  }
  append(...nodes: (Node | string)[]) {
    for (const node of nodes) this.appendChild(toNode(node));
  }
  prepend(...nodes: (Node | string)[]) {
    const first = this.firstChild;
    for (const node of nodes) this.insertBefore(toNode(node), first);
  }
  before(...nodes: (Node | string)[]) {
    for (const node of nodes) this.parentNode?.insertBefore(toNode(node), this);
  }
  after(...nodes: (Node | string)[]) {
    const { parentNode, nextSibling } = this;
    for (const node of nodes) parentNode?.insertBefore(toNode(node), nextSibling);
  }
  replaceWith(...nodes: (Node | string)[]) {
    this.before(...nodes);
    this.remove();
  }
  replaceChildren(...nodes: (Node | string)[]) {
    while (this.firstChild) this.removeChild(this.firstChild);
    this.append(...nodes);
  }

  get textContent(): string {
    let text = '';
    for (let child = this.firstChild; child; child = child.nextSibling) if (child.nodeType !== Node.COMMENT_NODE) text += child.textContent;
    return text;
  }
  set textContent(value: string | null) {
    const only = this.firstChild === this.lastChild ? this.firstChild : null;
    if (value && only instanceof Text) {
      only.data = value;
      return;
    }
    this.replaceChildren(...(value ? [value] : []));
  }
  cloneNode(deep = false): Node {
    const clone = this.cloneSelf();
    if (deep) for (let child = this.firstChild; child; child = child.nextSibling) clone.appendChild(child.cloneNode(true));
    return clone;
  }
  compareDocumentPosition(other: Node): number {
    if (other === this) return 0;
    const lineOf = (node: Node | null) => {
      const line: Node[] = [];
      for (; node; node = node.parentNode) line.unshift(node);
      return line;
    };
    const [own, others] = [lineOf(this), lineOf(other)];
    if (own[0] !== others[0]) return Node.DOCUMENT_POSITION_DISCONNECTED | Node.DOCUMENT_POSITION_FOLLOWING;
    let i = 0;
    while (own[i] === others[i]) i++;
    if (!own[i]) return Node.DOCUMENT_POSITION_CONTAINED_BY | Node.DOCUMENT_POSITION_FOLLOWING;
    if (!others[i]) return Node.DOCUMENT_POSITION_CONTAINS | Node.DOCUMENT_POSITION_PRECEDING;
    for (let next: Node | null = own[i]; next; next = next.nextSibling) if (next === others[i]) return Node.DOCUMENT_POSITION_FOLLOWING;
    return Node.DOCUMENT_POSITION_PRECEDING;
  }
  normalize() {}
}

export abstract class CharacterData extends Node {
  #data: string;
  constructor(type: number, name: string, data: unknown) {
    super(type, name);
    this.#data = String(data ?? '');
  }
  get data(): string {
    return this.#data;
  }
  set data(value: unknown) {
    const data = String(value ?? '');
    const oldValue = this.#data;
    if (data === oldValue) return;
    this.#data = data;
    if (this.number) host.setText(this.number, data);
    if (isWatched()) changed(this, 'characterData', { oldValue });
    wake();
  }
  get length() {
    return this.#data.length;
  }
  override get nodeValue(): string | null {
    return this.#data;
  }
  override set nodeValue(value) {
    this.data = value;
  }
  override get textContent(): string {
    return this.#data;
  }
  override set textContent(value: string | null) {
    this.data = value;
  }
}

export class Text extends CharacterData {
  constructor(data?: unknown) {
    super(Node.TEXT_NODE, '#text', data);
  }
  override canCopy() {
    return true;
  }
  override copy() {
    host.createText(this.number, this.data);
  }
  protected cloneSelf() {
    return new Text(this.data);
  }
}

export class Comment extends CharacterData {
  constructor(data?: unknown) {
    super(Node.COMMENT_NODE, '#comment', data);
  }
  protected cloneSelf() {
    return new Comment(this.data);
  }
}

/** A tag and attributes of an element the host has no copy of. */
const UNCOPIED = /^(script|noscript|meta|title|base|link|template|iframe)\b/;

function queryUncopied(top: Node, selector: string): Element[] {
  const tag = UNCOPIED.exec(selector)![1];
  const attributes = [...selector.matchAll(/\[([\w-]+)(?:=["']?([^"'\]]*)["']?)?\]/g)];
  const found: Element[] = [];
  const look = (node: Node) => {
    for (let child = node.firstChild; child; child = child.nextSibling) {
      const element = child as Element;
      const isMatch = element.localName === tag && attributes.every(([, name, value]) => (value === undefined ? element.hasAttribute(name) : element.getAttribute(name) === value));
      if (isMatch) found.push(element);
      look(child);
    }
  };
  look(top);
  return found;
}

/** A node that holds elements: the document, a fragment or an element. */
export abstract class ParentNode extends Node {
  get children(): NodeList<Element> {
    return listOf(this.childNodes.filter((child) => child.nodeType === Node.ELEMENT_NODE) as Element[]);
  }
  get childElementCount() {
    return this.children.length;
  }
  get firstElementChild(): Element | null {
    return this.children[0] ?? null;
  }
  get lastElementChild(): Element | null {
    return this.children.at(-1) ?? null;
  }
  querySelector(selector: string): Element | null {
    selector = String(selector);
    if (UNCOPIED.test(selector)) return queryUncopied(this, selector)[0] ?? null;
    const within = numberOf(this);
    return within || this === (page as Node) ? (nodeOf(host.query(within, selector)) as Element | null) : null;
  }
  querySelectorAll(selector: string): NodeList<Element> {
    selector = String(selector);
    if (UNCOPIED.test(selector)) return listOf(queryUncopied(this, selector));
    const within = numberOf(this);
    const found = within || this === (page as Node) ? host.queryAll(within, selector) : [];
    return listOf(found.map(nodeOf) as Element[]);
  }
  getElementsByTagName(tag: string) {
    return this.querySelectorAll(tag);
  }
  getElementsByClassName(names: string) {
    return this.querySelectorAll(names.trim().split(/\s+/).map((name) => `.${escapeSelector(name)}`).join(''));
  }
}

/** Copies ParentNode's members onto `Kind`'s own prototype, where a browser has them. */
export function takeParentNode(Kind: { prototype: object }): void {
  for (const name of Object.getOwnPropertyNames(ParentNode.prototype)) {
    if (name === 'constructor' || Object.hasOwn(Kind.prototype, name)) continue;
    Object.defineProperty(Kind.prototype, name, Object.getOwnPropertyDescriptor(ParentNode.prototype, name)!);
  }
}

export function escapeSelector(text: string): string {
  return String(text).replace(/^\d|[^\w-]/g, (c) => (/\d/.test(c) ? `\\3${c} ` : `\\${c}`));
}

export class DocumentFragment extends ParentNode {
  constructor() {
    super(Node.DOCUMENT_FRAGMENT_NODE, '#document-fragment');
  }
  protected cloneSelf() {
    return new DocumentFragment();
  }
}
takeParentNode(DocumentFragment);

Object.assign(Node.prototype, { ELEMENT_NODE: 1, TEXT_NODE: 3, COMMENT_NODE: 8, DOCUMENT_NODE: 9, DOCUMENT_FRAGMENT_NODE: 11 });
