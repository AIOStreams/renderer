import { expose } from './host';
import { setTimeout } from './tasks';

/** Writes are gathered for this long, as each writes everything. */
const SAVE_MS = 500;

export class Storage {
  readonly #items: Map<string, string>;
  readonly #changed: () => void;
  constructor(items: Iterable<[string, string]>, changed: () => void = () => undefined) {
    this.#items = new Map(items);
    this.#changed = changed;
  }
  get length() {
    return this.#items.size;
  }
  key(index: number) {
    return [...this.#items.keys()][index] ?? null;
  }
  getItem(key: unknown) {
    return this.#items.get(String(key)) ?? null;
  }
  setItem(key: unknown, value: unknown) {
    this.#items.set(String(key), String(value));
    this.#changed();
  }
  removeItem(key: unknown) {
    if (this.#items.delete(String(key))) this.#changed();
  }
  clear() {
    this.#items.clear();
    this.#changed();
  }
  entries() {
    return [...this.#items];
  }
}

/** Items can be read and written as properties too. */
const AS_PROPERTIES: ProxyHandler<Storage> = {
  get(storage, name) {
    if (typeof name === 'symbol') return undefined;
    if (!(name in storage)) return storage.getItem(name) ?? undefined;
    const own: unknown = Reflect.get(storage, name, storage);
    return typeof own === 'function' ? own.bind(storage) : own;
  },
  set(storage, name, value) {
    storage.setItem(name, value);
    return true;
  },
  has: (storage, name) => name in storage || storage.getItem(name) !== null,
  deleteProperty(storage, name) {
    storage.removeItem(name);
    return true;
  },
  ownKeys: (storage) => storage.entries().map(([key]) => key),
  getOwnPropertyDescriptor(storage, name) {
    const value = storage.getItem(name);
    return value === null ? undefined : { value, configurable: true, enumerable: true, writable: true };
  },
};
const create = (items: [string, string][], changed?: () => void) => new Proxy(new Storage(items, changed), AS_PROPERTIES);

let isSaving = false;

function saved(): [string, string][] {
  try {
    return JSON.parse(host.storage() || '[]') as [string, string][];
  } catch {
    return [];
  }
}

function save() {
  if (isSaving) host.setStorage(JSON.stringify(localStorage.entries()));
  isSaving = false;
}

export const localStorage: Storage = create(saved(), () => {
  if (!isSaving) setTimeout(save, SAVE_MS);
  isSaving = true;
});
export const sessionStorage = create([]);

expose({ hostStop: save });
