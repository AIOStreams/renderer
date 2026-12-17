import { Blob } from './data';

const PLAIN = /^[\w.*-]*$/;

function encodePair(text: string): string {
  if (PLAIN.test(text)) return text;
  return encodeURIComponent(text).replace(/%20/g, '+').replace(/[!'()~]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`);
}

function decodePair(text: string): string {
  if (PLAIN.test(text)) return text;
  const spaced = text.replace(/\+/g, ' ');
  try {
    return decodeURIComponent(spaced);
  } catch {
    return spaced;
  }
}

type Pairs = string | Iterable<readonly [unknown, unknown]> | Record<string, unknown>;

export class URLSearchParams {
  #pairs: [string, string][] = [];
  #changed: () => void;

  constructor(from: Pairs = '', changed: () => void = () => undefined) {
    this.#changed = changed;
    if (typeof from === 'string') {
      for (const part of from.replace(/^\?/, '').split('&').filter(Boolean)) {
        const at = part.indexOf('=');
        this.#pairs.push(at < 0 ? [decodePair(part), ''] : [decodePair(part.slice(0, at)), decodePair(part.slice(at + 1))]);
      }
      return;
    }
    const pairs = Symbol.iterator in from ? (from as Iterable<readonly [unknown, unknown]>) : Object.entries(from);
    for (const [name, value] of pairs) this.#pairs.push([String(name), String(value)]);
  }
  #set(pairs: [string, string][]) {
    this.#pairs = pairs;
    this.#changed();
  }
  get size() {
    return this.#pairs.length;
  }
  append(name: string, value: unknown) {
    this.#set([...this.#pairs, [String(name), String(value)]]);
  }
  delete(name: string) {
    this.#set(this.#pairs.filter((pair) => pair[0] !== name));
  }
  get(name: string) {
    return this.#pairs.find((pair) => pair[0] === name)?.[1] ?? null;
  }
  getAll(name: string) {
    return this.#pairs.filter((pair) => pair[0] === name).map((pair) => pair[1]);
  }
  has(name: string) {
    return this.get(name) !== null;
  }
  set(name: string, value: unknown) {
    const first = this.#pairs.findIndex((pair) => pair[0] === name);
    if (first < 0) return this.append(name, value);
    const kept = this.#pairs.filter((pair, i) => pair[0] !== name || i === first);
    this.#set(kept.map((pair) => (pair[0] === name ? [name, String(value)] : pair)));
  }
  sort() {
    this.#set([...this.#pairs].sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)));
  }
  forEach(f: (value: string, name: string, params: URLSearchParams) => void) {
    for (const [name, value] of this.#pairs) f(value, name, this);
  }
  entries() {
    return this.#pairs[Symbol.iterator]();
  }
  keys() {
    return this.#pairs.map((pair) => pair[0])[Symbol.iterator]();
  }
  values() {
    return this.#pairs.map((pair) => pair[1])[Symbol.iterator]();
  }
  [Symbol.iterator]() {
    return this.entries();
  }
  toString() {
    return this.#pairs.map(([name, value]) => `${encodePair(name)}=${encodePair(value)}`).join('&');
  }
}

const PARTS = ['href', 'origin', 'protocol', 'username', 'password', 'host', 'hostname', 'port', 'pathname', 'search', 'hash'] as const;
export type UrlPart = (typeof PARTS)[number];

const blobs = new Map<string, Blob>();
let lastBlob = 0;

export interface URL extends Record<Exclude<UrlPart, 'origin'>, string> {}
export class URL {
  #parts: string[];
  #params: URLSearchParams | null = null;
  #isQueryStale = false;

  constructor(url: unknown, base?: unknown) {
    const parts = host.parseUrl(String(url), base === undefined ? undefined : String(base));
    if (parts === undefined) throw new TypeError(`Failed to construct 'URL': Invalid URL`);
    this.#parts = parts.split('\n');
  }
  part(name: UrlPart): string {
    if (this.#isQueryStale) {
      this.#isQueryStale = false;
      this.setPart('search', String(this.#params));
    }
    return this.#parts[PARTS.indexOf(name)];
  }
  setPart(name: UrlPart, value: string) {
    if (name === 'href') this.#parts = new URL(value).#parts;
    else this.#parts = host.changeUrl(this.part('href'), name, value)?.split('\n') ?? this.#parts;
  }
  get origin() {
    return this.part('origin');
  }
  get searchParams() {
    return (this.#params ??= new URLSearchParams(this.part('search'), () => (this.#isQueryStale = true)));
  }
  resetParams() {
    this.#isQueryStale = false;
    this.#params = null;
  }
  toString() {
    return this.part('href');
  }
  toJSON() {
    return this.part('href');
  }

  static canParse(url: unknown, base?: unknown) {
    return host.parseUrl(String(url), base === undefined ? undefined : String(base)) !== undefined;
  }
  static createObjectURL(blob: Blob) {
    const url = `blob:page/${++lastBlob}`;
    blobs.set(url, blob);
    return url;
  }
  static revokeObjectURL(url: string) {
    blobs.delete(url);
  }
}
for (const name of PARTS) {
  if (name === 'origin') continue;
  Object.defineProperty(URL.prototype, name, {
    enumerable: true,
    get(this: URL) {
      return this.part(name);
    },
    set(this: URL, value: unknown) {
      this.setPart(name, String(value));
      this.resetParams();
    },
  });
}

export const blobOf = (url: string) => blobs.get(url);
