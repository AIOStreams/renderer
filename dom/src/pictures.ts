/* Pictures stay with the host. The page has their names and sizes. */
import { dataOf } from './data';
import { expose } from './host';
import { isInApp, pathInApp } from './scripts';

export interface Picture {
  name: string;
  width: number;
  height: number;
}

const waiting = new Map<number, (picture: Picture | null) => void>();
const loads = new Map<string, Promise<Picture | null>>();
const loaded = new Map<string, Picture>();
let lastId = 0;

function load(key: string, url?: string, file?: Uint8Array, name?: string): Promise<Picture | null> {
  const known = loads.get(key);
  if (known) return known;
  const loading = new Promise<Picture | null>((resolve) => {
    waiting.set(++lastId, resolve);
    host.loadPicture(lastId, url, file, name);
  });
  loads.set(key, loading);
  void loading.then((picture) => {
    if (picture) loaded.set(key, picture);
    // One that failed is worth another try.
    else loads.delete(key);
  });
  return loading;
}

export const loadedPicture = (url: string) => loaded.get(dataOf(url)?.picture?.name ?? url);

/** Nothing if its file has been cleared since. */
export const keptPicture = ({ name }: Picture) => load(name, undefined, undefined, name);

export function loadPicture(url: string): Promise<Picture | null> {
  const known = loads.get(url);
  if (known) return known;
  const data = dataOf(url);
  if (data?.picture) return keptPicture(data.picture);
  const file = data?.bytes ?? (isInApp(url) ? host.read(pathInApp(url)) : undefined);
  if (!file && isInApp(url)) return Promise.resolve(null);
  return load(url, file ? undefined : url, file);
}

/** Decodes it ahead of being drawn that wide, in pixels of the screen. */
export const preparePicture = ({ name, width, height }: Picture, across: number) =>
  new Promise((resolve) => {
    waiting.set(++lastId, resolve);
    host.preparePicture(lastId, name, across, Math.round((across * height) / width));
  });

expose({
  hostPicture(id: number, name: string | undefined, width: number, height: number) {
    waiting.get(id)?.(name ? { name, width, height } : null);
    waiting.delete(id);
  },
});
