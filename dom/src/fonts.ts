// The page's own fonts, from a font's bytes or a url() to them.
import { bytesOf } from './data';
import { EventTarget } from './events';
import { DOMException } from './exceptions';
import { fetch } from './fetch';
import { resolveUrl } from './location';
import { wake } from './tasks';

type Status = 'unloaded' | 'loading' | 'loaded' | 'error';

interface Descriptors {
  style?: string;
  weight?: string;
  stretch?: string;
  unicodeRange?: string;
  display?: string;
  featureSettings?: string;
}

let lastNumber = 0;
const loadedFaces = new WeakMap<FontFace, { number: number; bytes: Uint8Array }>();

export class FontFace {
  family: string;
  style: string;
  weight: string;
  stretch: string;
  unicodeRange: string;
  display: string;
  featureSettings: string;
  status: Status = 'unloaded';
  readonly loaded: Promise<FontFace>;
  #source: string | Uint8Array;
  #settle!: (bytes: Uint8Array | null) => void;

  constructor(family: string, source: string | ArrayBuffer | ArrayBufferView, descriptors: Descriptors = {}) {
    this.family = String(family);
    this.style = descriptors.style ?? 'normal';
    this.weight = String(descriptors.weight ?? 'normal');
    this.stretch = descriptors.stretch ?? 'normal';
    this.unicodeRange = descriptors.unicodeRange ?? 'U+0-10FFFF';
    this.display = descriptors.display ?? 'auto';
    this.featureSettings = descriptors.featureSettings ?? 'normal';
    this.loaded = new Promise((resolve, reject) => {
      this.#settle = (bytes) => {
        if (bytes && host.isFont(bytes)) {
          loadedFaces.set(this, { number: ++lastNumber, bytes });
          this.status = 'loaded';
          resolve(this);
        } else {
          this.status = 'error';
          reject(new DOMException('Not a font', 'SyntaxError'));
        }
      };
    });
    // A face that fails as it is made rejects before its maker can listen.
    this.loaded.catch(() => {});
    this.#source = typeof source === 'string' ? source : bytesOf(source).slice();
    if (typeof this.#source !== 'string') this.load();
  }

  load(): Promise<FontFace> {
    if (this.status !== 'unloaded') return this.loaded;
    this.status = 'loading';
    const source = this.#source;
    const url = typeof source === 'string' ? /url\(\s*(['"]?)(.*?)\1\s*\)/.exec(source)?.[2] : undefined;
    if (typeof source !== 'string') this.#settle(source);
    else if (!url) this.#settle(null);
    else
      fetch(resolveUrl(url))
        .then((answer) => (answer.ok ? answer.arrayBuffer() : null))
        .then((buffer) => this.#settle(buffer && new Uint8Array(buffer)), () => this.#settle(null));
    return this.loaded;
  }
}

function show(face: FontFace) {
  const { number, bytes } = loadedFaces.get(face)!;
  const weight = face.weight === 'bold' ? 700 : Number.parseFloat(face.weight) || 400;
  host.addFontFace(number, face.family, bytes, weight, /italic|oblique/.test(face.style));
  wake();
}

export class FontFaceSet extends EventTarget {
  readonly status = 'loaded';
  readonly ready = Promise.resolve(this);
  #faces = new Set<FontFace>();

  get size(): number {
    return this.#faces.size;
  }
  has(face: FontFace): boolean {
    return this.#faces.has(face);
  }
  add(face: FontFace): this {
    if (this.#faces.has(face)) return this;
    this.#faces.add(face);
    if (face.status === 'loaded') show(face);
    else face.loaded.then(() => this.#faces.has(face) && show(face), () => {});
    return this;
  }
  delete(face: FontFace): boolean {
    if (!this.#faces.delete(face)) return false;
    const loaded = loadedFaces.get(face);
    if (loaded) {
      host.removeFontFace(loaded.number);
      wake();
    }
    return true;
  }
  clear(): void {
    for (const face of [...this.#faces]) this.delete(face);
  }
  forEach(each: (face: FontFace, again: FontFace, set: FontFaceSet) => void, self?: unknown): void {
    for (const face of this.#faces) each.call(self, face, face, this);
  }
  values(): IterableIterator<FontFace> {
    return this.#faces.values();
  }
  keys(): IterableIterator<FontFace> {
    return this.#faces.values();
  }
  entries(): IterableIterator<[FontFace, FontFace]> {
    return this.#faces.entries();
  }
  [Symbol.iterator](): IterableIterator<FontFace> {
    return this.#faces.values();
  }
  check(): boolean {
    return true;
  }
  load(): Promise<FontFace[]> {
    return Promise.resolve([]);
  }
}
