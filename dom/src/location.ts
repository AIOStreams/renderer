import { EventTarget, HashChangeEvent, PopStateEvent } from './events';
import { queueTask } from './tasks';
import { URL, type UrlPart } from './url';

const url = new URL('https://localhost/index.html');
const entries: { href: string; state: unknown }[] = [];
let at = 0;

export function setAddress(href: string): void {
  url.setPart('href', href);
  entries.splice(0, Infinity, { href: url.href, state: null });
  at = 0;
}

export const resolveUrl = (address: string) => (/^(https?|data|blob):/.test(address) ? address : (host.parseUrl(address, url.href)?.split('\n')[0] ?? address));

function arrive(href: string, state: unknown) {
  const last = url.href;
  if (last === href) return;
  url.setPart('href', href);
  queueTask(() => {
    const tell = (event: InstanceType<typeof PopStateEvent> | InstanceType<typeof HashChangeEvent>) => EventTarget.prototype.dispatchEvent.call(globalThis, event);
    tell(new PopStateEvent('popstate', { state }));
    if (pageOf(last) === pageOf(href)) tell(new HashChangeEvent('hashchange', { oldURL: last, newURL: href }));
  });
}

const pageOf = (href: string) => href.split('#')[0];

/** Follows a link. One to anywhere but this page is for the app. */
export function navigate(href: string, replaces = false): void {
  if (href === url.href) return;
  if (pageOf(href) !== pageOf(url.href)) return host.openLink(href);
  if (replaces) entries[at] = { href, state: null };
  else entries.splice(++at, Infinity, { href, state: null });
  arrive(href, null);
}

type Location = Record<UrlPart, string> & { assign(url: string): void; replace(url: string): void; reload(): void; toString(): string };
export const location = {
  assign: (address: string) => navigate(new URL(address, url.href).href),
  replace: (address: string) => navigate(new URL(address, url.href).href, true),
  reload: () => host.reload(),
  toString: () => url.href,
} as Location;
for (const part of ['href', 'origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash'] as const)
  Object.defineProperty(location, part, {
    enumerable: true,
    get: () => url.part(part),
    set(value: unknown) {
      const next = new URL(part === 'href' ? new URL(value, url.href).href : url.href);
      if (part !== 'href') next.setPart(part, String(value));
      navigate(next.href);
    },
  });

export const history = {
  scrollRestoration: 'auto',
  get length() {
    return entries.length;
  },
  get state() {
    return entries[at].state;
  },
  pushState(state: unknown, _title: string, address?: string | null) {
    if (address != null) url.setPart('href', new URL(address, url.href).href);
    entries.splice(++at, Infinity, { href: url.href, state });
  },
  replaceState(state: unknown, _title: string, address?: string | null) {
    if (address != null) url.setPart('href', new URL(address, url.href).href);
    entries[at] = { href: url.href, state };
  },
  go(by = 0) {
    const entry = entries[at + by];
    if (!entry || !by) return;
    at += by;
    arrive(entry.href, entry.state);
  },
  back() {
    this.go(-1);
  },
  forward() {
    this.go(1);
  },
};
