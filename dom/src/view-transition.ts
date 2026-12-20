/* `document.startViewTransition`. The pseudo-elements it has in browsers are elements here, styled by `views.css`. */
import { isAnimatedIn } from './animation';
import { Document, document } from './document';
import { Element, HTML, pseudoElements } from './element';
import { report } from './events';
import { DOMException } from './exceptions';
import { DOMRect, rectOf } from './geometry';
import { HEIGHT, WIDTH } from './host';
import { clearTimeout, holdFrames, queueTask, setTimeout } from './tasks';
import { overlay, removeOverlay, type Node } from './tree';

const MOST_MS = 4000;

type Update = () => unknown;

interface Part {
  number: number;
  rect: DOMRect;
}

function deferred() {
  let resolve!: () => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<void>((...settle) => ([resolve, reject] = settle));
  return { promise, resolve, reject };
}

/** What moves by itself, by name, outer elements first. */
function partsOfPage(): Map<string, Part> {
  const root = { number: document.documentElement.number, rect: new DOMRect(0, 0, WIDTH, HEIGHT) };
  const parts = new Map([['root', root]]);
  const look = (node: Node) => {
    for (let child = node.firstChild; child; child = child.nextSibling) {
      if (child instanceof Element && child.hasAttribute('style')) {
        const name = child.style.getPropertyValue('view-transition-name') || 'none';
        const { number } = child;
        if (name !== 'none' && !parts.has(name) && host.isDisplayed(number)) parts.set(name, { number, rect: rectOf(child) });
      }
      look(child);
    }
  };
  look(document);
  return parts;
}

const placeOf = ({ x, y }: DOMRect) => `translate(${x}px, ${y}px)`;

let current: ViewTransition | undefined;

export class ViewTransition {
  readonly #updated = deferred();
  readonly #ready = deferred();
  readonly #finished = deferred();
  #overlay: Element | undefined;

  constructor(update: Update | undefined) {
    for (const { promise } of [this.#ready, this.#finished]) promise.catch(() => undefined);
    current?.skipTransition();
    current = this;
    queueTask(() => this.#run(update));
  }

  get updateCallbackDone() {
    return this.#updated.promise;
  }
  get ready() {
    return this.#ready.promise;
  }
  get finished() {
    return this.#finished.promise;
  }
  skipTransition() {
    this.#skip(new DOMException('The transition was skipped.', 'AbortError'));
  }

  async #run(update: Update | undefined) {
    const old = partsOfPage();
    if (current === this) {
      holdFrames(true);
      if (!host.keepViews([...old.values()].map(({ number }) => number).join())) this.skipTransition();
    }
    const timeout = setTimeout(() => this.skipTransition(), MOST_MS);
    try {
      await update?.();
      this.#updated.resolve();
    } catch (e) {
      report(e, 'in the update of a view transition');
      this.#updated.reject(e);
      this.#skip(e);
    }
    clearTimeout(timeout);
    if (current === this) this.#show(old);
  }

  #show(old: Map<string, Part>) {
    const now = partsOfPage();
    const views: [box: Element, kind: 'old' | 'new', part: Part][] = [];
    this.#overlay = new Element('view-transition', HTML);
    for (const name of new Set([...old.keys(), ...now.keys()])) {
      const [from, to] = [old.get(name), now.get(name)];
      const group = this.#addBox(this.#overlay, 'group', name, to ?? from!);
      group.style.setProperty('transform', placeOf((to ?? from!).rect));
      if (from && to) {
        group.setAttribute('paired', '');
        group.style.setProperty('--from', placeOf(from.rect));
      }
      const pair = this.#addBox(group, 'image-pair', name, to ?? from!);
      const addView = (kind: 'old' | 'new', part: Part, other?: Part) => {
        const box = this.#addBox(pair, kind, name, part);
        if (other && part.rect.width) box.style.setProperty('--scale', `${other.rect.width / part.rect.width}`);
        views.push([box, kind, part]);
      };
      if (from) addView('old', from, to);
      if (to) addView('new', to, from);
    }
    overlay(this.#overlay);
    host.showViews(this.#overlay.number, views.map(([box, kind, { number }]) => `${box.number} ${kind} ${number}`).join('\n'));
    this.#ready.resolve();
    holdFrames(false);
  }

  #addBox(parent: Element, kind: string, name: string, { rect }: Part): Element {
    const box = new Element(`view-transition-${kind}`, HTML);
    box.setAttribute('name', name);
    box.style.setProperty('width', `${rect.width}px`);
    box.style.setProperty('height', `${rect.height}px`);
    pseudoElements.set(`::${box.localName}(${name})`, box);
    return parent.appendChild(box);
  }

  #skip(reason: unknown) {
    if (current !== this) return;
    this.#end();
    this.#ready.reject(reason);
    this.updateCallbackDone.then(this.#finished.resolve, this.#finished.reject);
  }

  #end() {
    current = undefined;
    pseudoElements.clear();
    if (this.#overlay) removeOverlay(this.#overlay);
    host.endViews();
    holdFrames(false);
  }

  /** Ends it once nothing in it moves. */
  check() {
    if (!this.#overlay || host.isAnimated(this.#overlay.number) || isAnimatedIn(this.#overlay)) return;
    this.#end();
    this.#finished.resolve();
  }
}

export const checkViewTransition = () => current?.check();

Object.assign(Document.prototype, {
  startViewTransition(update?: Update | { update?: Update }) {
    return new ViewTransition(typeof update === 'function' ? update : update?.update);
  },
});
