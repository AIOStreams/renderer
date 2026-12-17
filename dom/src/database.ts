/*
 * IndexedDB with stores keyed by one field and indexes over one other. The host runs requests in the
 * order they are made, so transactions have nothing to wait for and nothing to roll back.
 */
import { Blob, fromBase64, toBase64 } from './data';
import { Event, EventTarget } from './events';
import { expose } from './host';
import { keptPicture, type Picture } from './pictures';

const waiting = new Map<number, (json: string | undefined) => void>();
let lastId = 0;

function ask(kind: string, store: string, key = '', value = ''): Promise<unknown> {
  return new Promise((resolve, reject) => {
    waiting.set(++lastId, (json) => (json === undefined ? reject(new Error('the database failed')) : resolve(unpack(json))));
    host.database(lastId, kind, store, key, value);
  });
}

expose({
  hostDatabase(id: number, json?: string) {
    waiting.get(id)?.(json);
    waiting.delete(id);
  },
});

type Packed = { $: 'date'; at: number } | { $: 'bytes' | 'buffer'; data: string } | { $: 'blob'; type: string; picture?: Picture; data: string };

/** What JSON has no word for, as objects it has. */
function pack(value: unknown): unknown {
  if (value instanceof Date) return { $: 'date', at: value.getTime() } satisfies Packed;
  if (value instanceof Blob) return { $: 'blob', type: value.type, picture: value.picture, data: toBase64(value.bytes) } satisfies Packed;
  if (value instanceof ArrayBuffer) return { $: 'buffer', data: toBase64(new Uint8Array(value)) } satisfies Packed;
  if (ArrayBuffer.isView(value)) return { $: 'bytes', data: toBase64(new Uint8Array(value.buffer, value.byteOffset, value.byteLength)) } satisfies Packed;
  if (Array.isArray(value)) return value.map(pack);
  if (typeof value !== 'object' || !value) return value;
  return Object.fromEntries(Object.entries(value).map(([name, v]) => [name, pack(v)]));
}

const unpack = (json: string): unknown => JSON.parse(json, json.includes('{"$":') ? revive : undefined);

function revive(_key: string, value: unknown): unknown {
  if (typeof value !== 'object' || !value || !('$' in value)) return value;
  const packed = value as Packed;
  switch (packed.$) {
    case 'date':
      return new Date(packed.at);
    case 'bytes':
      return fromBase64(packed.data);
    case 'buffer':
      return fromBase64(packed.data).buffer;
    case 'blob':
      return packed.picture ? Blob.ofPicture(packed.picture) : new Blob([fromBase64(packed.data)], { type: packed.type });
  }
}

/** A record is as good as gone once a picture's file has been cleared. */
async function isWhole(record: unknown): Promise<boolean> {
  const pictures = Object.values(record ?? {}).flatMap((part) => (part instanceof Blob && part.picture ? [part.picture] : []));
  const kept = await Promise.all(pictures.map(keptPicture));
  return record !== null && kept.every(Boolean);
}

export class IDBRequest extends EventTarget {
  result: unknown = undefined;
  error: unknown = null;
  readyState: 'pending' | 'done' = 'pending';
  /** Settles as the answer does, telling of it. */
  async follow(answer: Promise<unknown>) {
    let event = 'success';
    try {
      this.result = await answer;
    } catch (e) {
      this.error = e;
      event = 'error';
    }
    this.readyState = 'done';
    this.dispatchEvent(new Event(event));
  }
}

interface Shape {
  version: number;
  stores: Record<string, { keyPath: string | null; indexes: Record<string, string> }>;
}

export class IDBObjectStore {
  readonly #shape: Shape['stores'][string];
  readonly #place: string;
  constructor(
    readonly transaction: IDBTransaction,
    readonly name: string
  ) {
    this.#shape = transaction.db.shape.stores[name];
    this.#place = `${transaction.db.name}/${name}`;
  }
  get keyPath() {
    return this.#shape.keyPath;
  }
  #ask(kind: string, key?: unknown, value?: string) {
    return this.transaction.request(ask(kind, this.#place, key === undefined ? '' : JSON.stringify(key), value));
  }
  get(key: unknown) {
    const found = ask('get', this.#place, JSON.stringify(key));
    return this.transaction.request(found.then(async (value) => ((await isWhole(value)) ? value : undefined)));
  }
  getAll() {
    return this.#ask('all');
  }
  getAllKeys() {
    return this.#ask('keys');
  }
  put(value: Record<string, unknown>, key: unknown = value[this.keyPath ?? '']) {
    return this.#ask('put', key, JSON.stringify(pack(value)));
  }
  add(value: Record<string, unknown>, key?: unknown) {
    return this.put(value, key);
  }
  delete(key: unknown) {
    return this.#ask('delete', key);
  }
  clear() {
    return this.#ask('clear');
  }
  index(name: string) {
    return { getAllKeys: (value: unknown) => this.#ask('keys-by', value, this.#shape.indexes[name]) };
  }
  createIndex(name: string, field: string) {
    this.#shape.indexes[name] = field;
  }
}

export class IDBTransaction extends EventTarget {
  readonly error = null;
  #left = 0;
  #isOver = false;
  constructor(readonly db: IDBDatabase) {
    super();
    void Promise.resolve().then(() => this.#rest());
  }
  objectStore(name: string) {
    return new IDBObjectStore(this, name);
  }
  request(answer: Promise<unknown>) {
    this.#left++;
    const request = new IDBRequest();
    void request.follow(answer).then(async () => {
      this.#left--;
      // The promises its listeners settled may ask for more.
      await Promise.resolve();
      await Promise.resolve();
      this.#rest();
    });
    return request;
  }
  #rest() {
    if (this.#left || this.#isOver) return;
    this.#isOver = true;
    this.dispatchEvent(new Event('complete'));
  }
  commit() {}
  abort() {}
}

export class IDBDatabase extends EventTarget {
  constructor(
    readonly name: string,
    readonly shape: Shape
  ) {
    super();
  }
  get version() {
    return this.shape.version;
  }
  get objectStoreNames() {
    const names = Object.keys(this.shape.stores);
    return Object.assign(names, { contains: (name: string) => names.includes(name) });
  }
  createObjectStore(name: string, options?: { keyPath?: string }) {
    this.shape.stores[name] = { keyPath: options?.keyPath ?? null, indexes: {} };
    return new IDBObjectStore(new IDBTransaction(this), name);
  }
  transaction() {
    return new IDBTransaction(this);
  }
  close() {}
}

async function open(request: IDBRequest, name: string, version: number) {
  const shape = (await ask('get', name)) as Shape | null;
  const db = new IDBDatabase(name, shape ?? { version: 0, stores: {} });
  const oldVersion = db.version;
  if (oldVersion >= version) return db;
  db.shape.version = version;
  request.result = db;
  request.dispatchEvent(Object.assign(new Event('upgradeneeded'), { oldVersion, newVersion: version }));
  await ask('put', name, '', JSON.stringify(db.shape));
  return db;
}

export const indexedDB = {
  open(name: string, version = 1) {
    const request = new IDBRequest();
    void request.follow(open(request, name, version));
    return request;
  },
};
