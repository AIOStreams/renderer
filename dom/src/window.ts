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
import { DOMRect, DOMRectReadOnly, Metric, metricOf, type ScrollOptions } from './geometry';
import { HEIGHT, POINTER, RATIO, WIDTH, define } from './host';
import { history, location, resolveUrl } from './location';
import { MediaQueryList } from './media';
import { MutationObserver } from './mutations';
import * as observers from './observers';
import { WebSocket } from './sockets';
import { Storage, localStorage, sessionStorage } from './storage';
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

const crypto = {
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
    Document,
    DocumentFragment,
    // No element has one.
    ShadowRoot: class ShadowRoot extends DocumentFragment {},
    DOMException,
    DOMRect,
    DOMRectReadOnly,
    Image,
    MediaQueryList,
    MessageChannel,
    MessagePort,
    MutationObserver,
    Node,
    NodeFilter,
    Storage,
    Text,
    URL,
    URLSearchParams,
    WebSocket,
    Window,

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
    innerWidth: WIDTH,
    innerHeight: HEIGHT,
    outerWidth: WIDTH,
    outerHeight: HEIGHT,
    devicePixelRatio: RATIO,
    screenX: 0,
    screenY: 0,
    screen: {
      width: WIDTH,
      height: HEIGHT,
      availWidth: WIDTH,
      availHeight: HEIGHT,
      colorDepth: 24,
      orientation: Object.assign(new EventTarget(), { type: 'landscape-primary', angle: 0 }),
    },
    visualViewport: Object.assign(new EventTarget(), { width: WIDTH, height: HEIGHT, scale: 1, offsetLeft: 0, offsetTop: 0, pageLeft: 0, pageTop: 0 }),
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
  const scrollPositions = { scrollX: Metric.ScrollLeft, pageXOffset: Metric.ScrollLeft, scrollY: Metric.ScrollTop, pageYOffset: Metric.ScrollTop };
  for (const [name, metric] of Object.entries(scrollPositions))
    Object.defineProperty(globalThis, name, { configurable: true, get: () => metricOf(document.documentElement, metric) });
}
