import { Event, EventTarget } from './events';
import { DOMException } from './exceptions';
import { ReadableStream } from './streams';
import { queueTask } from './tasks';
import { blobOf } from './url';
import type { Picture } from './pictures';

type Bytes = ArrayBuffer | ArrayBufferView;

export function bytesOf(data: Bytes | null | undefined): Uint8Array {
  if (data instanceof Uint8Array) return data;
  if (ArrayBuffer.isView(data)) return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  return new Uint8Array(data ?? new ArrayBuffer(0));
}

export class TextEncoder {
  readonly encoding = 'utf-8';
  encode(text = '') {
    return host.encode(String(text));
  }
}

export class TextDecoder {
  readonly encoding: string;
  constructor(label = 'utf-8') {
    this.encoding = label.toLowerCase();
  }
  decode(data?: Bytes) {
    return host.decode(bytesOf(data)).replace(/^﻿/, '');
  }
}

const DIGITS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';

export function btoa(text: unknown): string {
  const from = String(text);
  let out = '';
  for (let i = 0; i < from.length; i += 3) {
    const [a, b, c] = [from.charCodeAt(i), from.charCodeAt(i + 1), from.charCodeAt(i + 2)];
    if (a > 255 || b > 255 || c > 255) throw new DOMException('The string contains characters outside of the Latin1 range.', 'InvalidCharacterError');
    out += DIGITS[a >> 2] + DIGITS[((a & 3) << 4) | (b >> 4)];
    out += i + 1 < from.length ? DIGITS[((b & 15) << 2) | (c >> 6)] : '=';
    out += i + 2 < from.length ? DIGITS[c & 63] : '=';
  }
  return out;
}

export function atob(text: unknown): string {
  let out = '';
  let held = 0;
  let bits = 0;
  for (const c of String(text).replace(/[\s=]/g, '')) {
    held = (held << 6) | DIGITS.indexOf(c);
    bits += 6;
    if (bits < 8) continue;
    bits -= 8;
    out += String.fromCharCode((held >> bits) & 255);
  }
  return out;
}

export function toBase64(bytes: Uint8Array): string {
  let text = '';
  for (let i = 0; i < bytes.length; i += 8192) text += String.fromCharCode(...bytes.subarray(i, i + 8192));
  return btoa(text);
}

export const fromBase64 = (text: string) => Uint8Array.from(atob(text), (c) => c.charCodeAt(0));

export class Blob {
  readonly bytes: Uint8Array;
  readonly type: string;
  /** For a picture, whose bytes stay with the host. */
  picture?: Picture;

  constructor(parts: (Blob | Bytes | string)[] = [], options?: { type?: string }) {
    const all = parts.map((part) => (part instanceof Blob ? part.bytes : typeof part === 'string' ? host.encode(part) : bytesOf(part)));
    this.bytes = new Uint8Array(all.reduce((size, part) => size + part.length, 0));
    let at = 0;
    for (const part of all) {
      this.bytes.set(part, at);
      at += part.length;
    }
    this.type = (options?.type ?? '').toLowerCase();
  }
  static ofPicture(picture: Picture) {
    return Object.assign(new Blob([], { type: 'image/jpeg' }), { picture });
  }
  get size() {
    return this.bytes.length;
  }
  slice(start?: number, end?: number, type = '') {
    return new Blob([this.bytes.subarray(start, end)], { type });
  }
  async arrayBuffer() {
    return this.bytes.slice().buffer;
  }
  async text() {
    return host.decode(this.bytes);
  }
  stream() {
    const bytes = this.bytes.slice();
    return new ReadableStream<Uint8Array>({
      start(controller) {
        if (bytes.length) controller.enqueue(bytes);
        controller.close();
      },
    });
  }
}

export class File extends Blob {
  readonly lastModified: number;
  constructor(parts: (Blob | Bytes | string)[], readonly name: string, options?: { type?: string; lastModified?: number }) {
    super(parts, options);
    this.lastModified = options?.lastModified ?? Date.now();
  }
}

export class FileList {
  readonly length: number;
  [index: number]: File;
  constructor(files: File[] = []) {
    files.forEach((file, i) => (this[i] = file));
    this.length = files.length;
  }
  item(index: number): File | null {
    return this[index] ?? null;
  }
  *[Symbol.iterator]() {
    for (let i = 0; i < this.length; i++) yield this[i];
  }
}

export class FileReader extends EventTarget {
  result: string | ArrayBuffer | null = null;
  readonly error = null;
  #give(result: string | ArrayBuffer) {
    queueTask(() => {
      this.result = result;
      this.dispatchEvent(new Event('load'));
      this.dispatchEvent(new Event('loadend'));
    });
  }
  readAsDataURL(file: Blob) {
    this.#give(`data:${file.type || 'application/octet-stream'};base64,${toBase64(file.bytes)}`);
  }
  readAsText(file: Blob) {
    this.#give(host.decode(file.bytes));
  }
  readAsArrayBuffer(file: Blob) {
    this.#give(file.bytes.slice().buffer);
  }
}

export class FormData {
  readonly #entries: [string, unknown][] = [];
  append(name: string, value: unknown) {
    this.#entries.push([name, value]);
  }
  get(name: string) {
    return this.#entries.find((entry) => entry[0] === name)?.[1] ?? null;
  }
  [Symbol.iterator]() {
    return this.#entries[Symbol.iterator]();
  }
}

/** What an address of the page's own holds, or nothing for one that has to be fetched. */
export function dataOf(url: string): { bytes: Uint8Array; type: string; picture?: Picture } | null {
  if (url.startsWith('blob:')) return blobOf(url) ?? new Blob();
  const [, about, data] = /^data:([^,]*),(.*)$/s.exec(url) ?? [];
  if (data === undefined) return null;
  const isBase64 = /;base64$/i.test(about);
  return {
    bytes: isBase64 ? fromBase64(data) : host.encode(decodeURIComponent(data)),
    type: (isBase64 ? about.slice(0, -';base64'.length) : about) || 'text/plain;charset=US-ASCII',
  };
}
