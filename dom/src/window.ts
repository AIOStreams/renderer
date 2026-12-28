/* Puts everything where scripts look for it. */
import * as animation from './animation';
import * as canvas from './canvas';
import { structuredClone } from './clone';
import * as data from './data';
import * as database from './database';
import { Document, NodeFilter, document, selection } from './document';
import * as element from './element';
import * as elements from './elements';
import * as events from './events';
import { DOMException } from './exceptions';
import * as fetching from './fetch';
import { clipboard, showKeyboardField } from './fields';
import { FontFace, FontFaceSet } from './fonts';
import { DOMRect, DOMRectReadOnly, Metric, metricOf, type ScrollOptions } from './geometry';
import { HEIGHT, POINTER, RATIO, WIDTH, define, setShape } from './host';
import { history, location, resolveUrl } from './location';
import { DOMMatrix, DOMMatrixReadOnly, DOMPoint, DOMPointReadOnly } from './matrix';
import { MediaQueryList, tellMediaQueries } from './media';
import { MutationObserver } from './mutations';
import * as observers from './observers';
import { WebSocket } from './sockets';
import { Storage, localStorage, sessionStorage } from './storage';
import { DecompressionStream, ReadableStream, TransformStream, WritableStream } from './streams';
import { CSSStyleDeclaration, propertyOf } from './style';
import { queueTask } from './tasks';
import { CharacterData, Comment, DocumentFragment, Node, Text, escapeSelector, numberOf } from './tree';
import { URL, URLSearchParams } from './url';

const { EventTarget } = events;

class Window extends EventTarget {}

class MessagePort extends EventTarget {
  other!: MessagePort;
  onmessage: unknown = null;
  postMessage(message: unknown) {
    queueTask(() => this.other.dispatchEvent(new events.MessageEvent('message', { data: message })));
  }
  start() {}
  close() {}
}
class MessageChannel {
  readonly port1 = new MessagePort();
  readonly port2 = new MessagePort();
  constructor() {
    this.port1.other = this.port2;
    this.port2.other = this.port1;
  }
}

class ScreenOrientation extends EventTarget {
  get type() {
    return WIDTH > HEIGHT ? 'landscape-primary' : 'portrait-primary';
  }
  get angle() {
    return 0;
  }
}
const screen = {
  get width() {
    return WIDTH;
  },
  get height() {
    return HEIGHT;
  },
  get availWidth() {
    return WIDTH;
  },
  get availHeight() {
    return HEIGHT;
  },
  colorDepth: 24,
  orientation: new ScreenOrientation(),
};

class VisualViewport extends EventTarget {
  readonly scale = 1;
  readonly offsetLeft = 0;
  readonly offsetTop = 0;
  readonly pageLeft = 0;
  readonly pageTop = 0;
  get width() {
    return WIDTH;
  }
  get height() {
    return HEIGHT;
  }
}
const visualViewport = new VisualViewport();

class Image extends elements.HTMLImageElement {
  constructor() {
    super('img');
  }
}

/** A custom property set on an element or above it is answered without the host. */
function computedValue(of: element.Element, property: string): string {
  if (property.startsWith('--'))
    for (let at: element.Element | null = of; at; at = at.parentElement) {
      const value = at.style.values.get(property);
      if (value) return value;
    }
  const node = numberOf(of);
  return node ? host.computedStyle(node, property) : '';
}
const COMPUTED: ProxyHandler<element.Element> = {
  get(of, name) {
    if (typeof name !== 'string') return undefined;
    if (name === 'getPropertyValue') return (property: string) => computedValue(of, property);
    return computedValue(of, propertyOf(name));
  },
};

function describe(value: unknown): string {
  if (value instanceof Error) return value.stack ?? String(value);
  if (typeof value !== 'object' || !value) return String(value);
  try {
    return JSON.stringify(value)?.slice(0, 300) ?? String(value);
  } catch {
    return String(value);
  }
}
const logAs = (level: string) => (...all: unknown[]) => host.log(`${level}: ${all.map(describe).join(' ').slice(0, 1200)}`);
const ignore = () => undefined;

type Bytes = ArrayBuffer | ArrayBufferView;
type Algorithm = string | { name?: string };

const HASHES = ['SHA-1', 'SHA-256', 'SHA-384', 'SHA-512'];

/** Its name as `among` spells it, matched without case as WebCrypto's are. */
function algorithm(given: unknown, among: string[]): string | undefined {
  const name = typeof given === 'string' ? given : (given as { name?: unknown } | null)?.name;
  return typeof name === 'string' ? among.find((known) => known.toLowerCase() === name.toLowerCase()) : undefined;
}

const unsupported = () => new DOMException('The algorithm is not supported.', 'NotSupportedError');

class CryptoKey {
  readonly type = 'secret';
  readonly extractable = false;
  constructor(
    readonly algorithm: { name: string },
    readonly usages: string[],
  ) {}
}
const secrets = new WeakMap<CryptoKey, Uint8Array>();

/** Digests and PBKDF2. The rest rejects as an algorithm a browser lacks does, so libraries use their own code. */
const subtle = {
  async digest(hash: Algorithm, bytes: Bytes) {
    const name = algorithm(hash, HASHES);
    const out = name && host.digest(name, data.bytesOf(bytes));
    if (!out) throw unsupported();
    return out.slice().buffer;
  },
  async importKey(format: string, bytes: Bytes, kind: Algorithm, extractable: boolean, usages: string[]) {
    if (format !== 'raw' || algorithm(kind, ['PBKDF2']) !== 'PBKDF2') throw unsupported();
    if (extractable) throw new DOMException('A PBKDF2 key cannot be extractable.', 'SyntaxError');
    const key = new CryptoKey({ name: 'PBKDF2' }, [...usages]);
    secrets.set(key, data.bytesOf(bytes).slice());
    return key;
  },
  async deriveBits(params: { name?: string; hash?: Algorithm; salt?: Bytes; iterations?: number }, key: CryptoKey, length: number) {
    const secret = secrets.get(key);
    if (algorithm(params, ['PBKDF2']) !== 'PBKDF2' || !secret) throw unsupported();
    if (!key.usages.includes('deriveBits')) throw new DOMException('The key cannot derive bits.', 'InvalidAccessError');
    if (!length || length % 8 || !params.iterations) throw new DOMException('PBKDF2 needs iterations and whole bytes.', 'OperationError');
    const hash = algorithm(params.hash, HASHES);
    const out = hash && host.pbkdf2(hash, secret, data.bytesOf(params.salt), params.iterations, length / 8);
    if (!out) throw unsupported();
    return out.slice().buffer;
  },
  ...Object.fromEntries(
    ['encrypt', 'decrypt', 'sign', 'verify', 'generateKey', 'deriveKey', 'exportKey', 'wrapKey', 'unwrapKey'].map((name) => [
      name,
      () => Promise.reject(unsupported()),
    ]),
  ),
};

const crypto = {
  subtle,
  getRandomValues<T extends ArrayBufferView>(into: T): T {
    data.bytesOf(into).set(host.random(into.byteLength));
    return into;
  },
  randomUUID() {
    const bytes = host.random(16);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    const hex = [...bytes].map((byte) => byte.toString(16).padStart(2, '0')).join('');
    return hex.replace(/^(.{8})(.{4})(.{4})(.{4})/, '$1-$2-$3-$4-');
  },
};

export function setUpWindow(userAgent: string, language: string): void {
  const { report: _report, ...eventKinds } = events;
  const { reflect: _reflect, reflectFlags: _reflectFlags, HTML: _html, SVG: _svg, ...elementKinds } = element;
  const { CLASSES: _classes, ...htmlElements } = elements;
  const { showCanvases: _showCanvases, ...canvasKinds } = canvas;
  const { dataOf: _dataOf, bytesOf: _bytesOf, toBase64: _toBase64, fromBase64: _fromBase64, ...dataKinds } = data;
  const { tellObservers: _tellObservers, ...observerKinds } = observers;
  const all: Record<string, unknown> = {
    ...eventKinds,
    ...elementKinds,
    ...htmlElements,
    ...canvasKinds,
    ...dataKinds,
    ...database,
    ...fetching,
    ...observerKinds,
    Animation: animation.Animation,
    CSSTransition: animation.CSSTransition,
    KeyframeEffect: animation.KeyframeEffect,
    // Lists of nodes are plain arrays here.
    NodeList: class NodeList {},
    CharacterData,
    Comment,
    CSSStyleDeclaration,
    DecompressionStream,
    Document,
    DocumentFragment,
    // No element has one.
    ShadowRoot: class ShadowRoot extends DocumentFragment {},
    DOMException,
    DOMMatrix,
    DOMMatrixReadOnly,
    DOMPoint,
    DOMPointReadOnly,
    DOMRect,
    DOMRectReadOnly,
    FontFace,
    FontFaceSet,
    Image,
    MediaQueryList,
    MessageChannel,
    MessagePort,
    MutationObserver,
    Node,
    NodeFilter,
    ReadableStream,
    Storage,
    Text,
    TransformStream,
    URL,
    URLSearchParams,
    WebSocket,
    Window,
    WritableStream,

    window: globalThis,
    self: globalThis,
    parent: globalThis,
    top: globalThis,
    frames: globalThis,
    document,
    location,
    history,
    localStorage,
    sessionStorage,
    crypto,
    structuredClone,
    origin: location.origin,
    isSecureContext: true,
    screenX: 0,
    screenY: 0,
    screen,
    visualViewport,
    navigator: {
      userAgent,
      language,
      languages: [...new Set([language, language.split('-')[0]])],
      platform: 'Linux',
      vendor: '',
      onLine: true,
      hardwareConcurrency: 4,
      maxTouchPoints: POINTER === 1 ? 5 : 0,
      cookieEnabled: false,
      userActivation: { isActive: true, hasBeenActive: true },
      getGamepads: () => [],
      vibrate: () => false,
      sendBeacon: () => false,
      clipboard,
    },
    performance: {
      timeOrigin: Date.now() - host.now(),
      now: () => host.now(),
      mark: ignore,
      measure: ignore,
      clearMarks: ignore,
      clearMeasures: ignore,
      getEntriesByType: () => [],
      getEntriesByName: () => [],
    },
    console: {
      log: logAs('log'),
      info: logAs('info'),
      warn: logAs('warn'),
      error: logAs('error'),
      trace: logAs('trace'),
      ...Object.fromEntries(['assert', 'count', 'debug', 'dir', 'group', 'groupCollapsed', 'groupEnd', 'table', 'time', 'timeEnd'].map((name) => [name, ignore])),
    },
    CSS: { escape: escapeSelector, supports: (a: string, b?: string) => host.supports(b === undefined ? String(a) : `${a}: ${b}`) },
    matchMedia: (query: unknown) => new MediaQueryList(String(query)),
    getComputedStyle: (of: element.Element) => new Proxy(of, COMPUTED),
    getSelection: () => selection,
    scrollTo: (a?: number | ScrollOptions, b?: number) => document.documentElement.scrollTo(a, b),
    scroll: (a?: number | ScrollOptions, b?: number) => document.documentElement.scrollTo(a, b),
    scrollBy: (a?: number | ScrollOptions, b?: number) => document.documentElement.scrollBy(a, b),
    open(address: string) {
      host.openLink(resolveUrl(String(address)));
      return null;
    },
    close: ignore,
    focus: ignore,
    alert: ignore,
  };
  for (const [name, value] of Object.entries(all)) define(name, value);
  for (const name of ['addEventListener', 'removeEventListener', 'dispatchEvent'] as const) define(name, EventTarget.prototype[name]);
  const sizes = { innerWidth: () => WIDTH, innerHeight: () => HEIGHT, outerWidth: () => WIDTH, outerHeight: () => HEIGHT, devicePixelRatio: () => RATIO };
  for (const [name, get] of Object.entries(sizes)) Object.defineProperty(globalThis, name, { configurable: true, get });
  const scrollPositions = { scrollX: Metric.ScrollLeft, pageXOffset: Metric.ScrollLeft, scrollY: Metric.ScrollTop, pageYOffset: Metric.ScrollTop };
  for (const [name, metric] of Object.entries(scrollPositions))
    Object.defineProperty(globalThis, name, { configurable: true, get: () => metricOf(document.documentElement, metric) });
}

export function resizeWindow(width: number, height: number, ratio: number): void {
  const wasWide = WIDTH > HEIGHT;
  const wasTaller = HEIGHT > height;
  setShape(width, height, ratio);
  tellMediaQueries();
  const tell = (type: string) => EventTarget.prototype.dispatchEvent.call(globalThis, new events.Event(type));
  if (wasWide !== WIDTH > HEIGHT) {
    screen.orientation.dispatchEvent(new events.Event('change'));
    tell('orientationchange');
  }
  tell('resize');
  visualViewport.dispatchEvent(new events.Event('resize'));
  if (wasTaller) showKeyboardField();
}
