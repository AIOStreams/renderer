import { DOMRect, rectOf } from './geometry';
import { HEIGHT, RATIO, WIDTH, expose } from './host';
import { run, wake } from './tasks';
import { nodeOf, numberOf } from './tree';
import type { Element } from './element';

interface ResizeEntry {
  target: Element;
  contentRect: DOMRect;
  contentBoxSize: { inlineSize: number; blockSize: number }[];
  borderBoxSize: { inlineSize: number; blockSize: number }[];
  devicePixelContentBoxSize: { inlineSize: number; blockSize: number }[];
}

const sizeObservers = new Map<Element, Set<ResizeObserver>>();
const resized = new Map<ResizeObserver, ResizeEntry[]>();

/** The host tells of watched boxes that changed size after a layout. */
export class ResizeObserver {
  readonly #elements = new Set<Element>();
  constructor(readonly callback: (entries: ResizeEntry[], observer: ResizeObserver) => void) {}
  observe(element: Element) {
    this.#elements.add(element);
    const observers = sizeObservers.get(element) ?? new Set();
    sizeObservers.set(element, observers.add(this));
    element.isSizeWatched = true;
    if (numberOf(element)) host.watchSize(element.number, true);
    wake();
  }
  unobserve(element: Element) {
    const observers = sizeObservers.get(element);
    if (!this.#elements.delete(element) || !observers) return;
    observers.delete(this);
    if (observers.size) return;
    sizeObservers.delete(element);
    element.isSizeWatched = false;
    if (element.number) host.watchSize(element.number, false);
  }
  disconnect() {
    for (const element of [...this.#elements]) this.unobserve(element);
  }
}

expose({
  hostResized(node: number, clientWidth: number, clientHeight: number, width: number, height: number) {
    const target = nodeOf(node) as Element | null;
    if (!target) return;
    const box = (inlineSize: number, blockSize: number) => [{ inlineSize, blockSize }];
    const entry = {
      target,
      contentRect: new DOMRect(0, 0, clientWidth, clientHeight),
      contentBoxSize: box(clientWidth, clientHeight),
      borderBoxSize: box(width, height),
      devicePixelContentBoxSize: box(Math.round(clientWidth * RATIO), Math.round(clientHeight * RATIO)),
    };
    for (const observer of sizeObservers.get(target) ?? []) resized.set(observer, [...(resized.get(observer) ?? []), entry]);
  },
});

interface IntersectionEntry {
  target: Element;
  isIntersecting: boolean;
  intersectionRatio: number;
  boundingClientRect: DOMRect;
  intersectionRect: DOMRect;
  rootBounds: DOMRect;
  time: number;
}

const sightObservers = new Set<IntersectionObserver>();

/** Tells whether elements are in the window, whatever the root and the thresholds. */
export class IntersectionObserver {
  readonly #seen = new Map<Element, boolean | null>();
  readonly #margin: number;
  constructor(
    readonly callback: (entries: IntersectionEntry[], observer: IntersectionObserver) => void,
    options?: { rootMargin?: string }
  ) {
    this.#margin = parseFloat(options?.rootMargin ?? '') || 0;
  }
  observe(element: Element) {
    this.#seen.set(element, null);
    sightObservers.add(this);
    wake();
  }
  unobserve(element: Element) {
    this.#seen.delete(element);
  }
  disconnect() {
    this.#seen.clear();
    sightObservers.delete(this);
  }
  takeRecords() {
    return [];
  }
  look() {
    const entries: IntersectionEntry[] = [];
    const margin = this.#margin;
    for (const [target, last] of this.#seen) {
      const rect = rectOf(target);
      const isInside = rect.left < WIDTH + margin && rect.right > -margin && rect.top < HEIGHT + margin && rect.bottom > -margin;
      const isIntersecting = target.isConnected && rect.width > 0 && isInside;
      if (isIntersecting === last) continue;
      this.#seen.set(target, isIntersecting);
      entries.push({
        target,
        isIntersecting,
        intersectionRatio: isIntersecting ? 1 : 0,
        boundingClientRect: rect,
        intersectionRect: rect,
        rootBounds: new DOMRect(0, 0, WIDTH, HEIGHT),
        time: host.now(),
      });
    }
    if (entries.length) run(this.callback as never, [entries, this], 'in an IntersectionObserver');
  }
}

export function tellObservers(): void {
  for (const [observer, entries] of resized) run(observer.callback as never, [entries, observer], 'in a ResizeObserver');
  resized.clear();
  for (const observer of [...sightObservers]) observer.look();
}
