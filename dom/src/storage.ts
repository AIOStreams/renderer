import { expose } from './host';
import { setTimeout } from './tasks';

/** Writes are gathered for this long, as each writes everything. */
const SAVE_MS = 500;

/** The Storage inside each proxy, for its methods called on the proxy. */
const inside = new WeakMap<object, Storage>();

export class Storage {
  readonly #items: Map<string, string>;
  readonly #changed: () => void;
  constructor(items: Iterable<[string, string]>, changed: () => void = () => undefined) {
    this.#items = new Map(items);
    this.#changed = changed;
  }
  get length() {
    return Storage.of(this).#items.size;
  }
  key(index: number) {
    return [...Storage.of(this).#items.keys()][index] ?? null;
  }
  getItem(key: unknown) {
    return Storage.of(this).#items.get(String(key)) ?? null;
  }
  setItem(key: unknown, value: unknown) {
    const own = Storage.of(this);
    own.#items.set(String(key), String(value));
    own.#changed();
  }
  removeItem(key: unknown) {
    const own = Storage.of(this);
    if (own.#items.delete(String(key))) own.#changed();
  }
  clear() {
    const own = Storage.of(this);
    own.#items.clear();
    own.#changed();
  }
  entries() {
    return [...Storage.of(this).#items];
  }
  static of(storage: Storage): Storage {
    return inside.get(storage) ?? storage;
  }
}

/** Items can be read and written as properties too. */
const AS_PROPERTIES: ProxyHandler<Storage> = {
  get(storage, name, proxy) {
    if (typeof name === 'symbol') return undefined;
    if (!(name in storage)) return storage.getItem(name) ?? undefined;
    // Bound to the proxy, which is what a script sees as `localStorage`.
    const own: unknown = Reflect.get(storage, name, storage);
    return typeof own === 'function' ? own.bind(proxy) : own;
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
function create(items: [string, string][], changed?: () => void): Storage {
  const storage = new Storage(items, changed);
  const proxy = new Proxy(storage, AS_PROPERTIES);
  inside.set(proxy, storage);
  return proxy;
}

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
