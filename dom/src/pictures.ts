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
let lastId = 0;

export function loadPicture(url: string): Promise<Picture | null> {
  const known = loads.get(url);
  if (known) return known;
  const data = dataOf(url);
  if (data?.picture) return Promise.resolve(data.picture);
  const file = data?.bytes ?? (isInApp(url) ? host.read(pathInApp(url)) : undefined);
  if (!file && isInApp(url)) return Promise.resolve(null);
  const load = new Promise<Picture | null>((resolve) => {
    waiting.set(++lastId, resolve);
    host.loadPicture(lastId, file ? undefined : url, file);
  });
  loads.set(url, load);
  // One that failed is worth another try.
  void load.then((picture) => picture || loads.delete(url));
  return load;
}

expose({
  hostPicture(id: number, name: string | undefined, width: number, height: number) {
    waiting.get(id)?.(name ? { name, width, height } : null);
    waiting.delete(id);
  },
});
