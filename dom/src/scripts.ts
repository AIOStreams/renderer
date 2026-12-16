import { Event, report } from './events';
import { expose } from './host';
import { location } from './location';
import { URL } from './url';
import { queueTask } from './tasks';
import type { HTMLScriptElement } from './elements';

const waiting = new Map<number, HTMLScriptElement>();
let lastId = 0;
let whenNoneWait: (() => void) | null = null;

/** The path in the app of a file at one of the page's own addresses. */
export function pathInApp(url: string): string {
  const folder = location.pathname.replace(/[^/]*$/, '');
  const { pathname } = new URL(url, location.href);
  return pathname.startsWith(folder) ? pathname.slice(folder.length) : pathname.slice(1);
}

export const isInApp = (url: string) => url.startsWith(`${location.origin}/`);

/** Runs a script at once, or after those before it when it is a file. */
export function runScript(element: HTMLScriptElement): void {
  if (element.hasAttribute('src')) {
    waiting.set(++lastId, element);
    host.runScript(lastId, pathInApp(element.src));
    return;
  }
  const document = element.ownerDocument!;
  document.currentScript = element;
  try {
    // Indirect, so that it runs in the global scope.
    (0, eval)(element.textContent);
  } catch (e) {
    report(e, 'in a script');
  }
  document.currentScript = null;
}

/** Calls back once no script waits to be run. */
export function afterScripts(callback: () => void): void {
  whenNoneWait = callback;
  if (!waiting.size) queueTask(finish);
}

function finish() {
  const callback = whenNoneWait;
  whenNoneWait = null;
  callback?.();
}

expose({
  hostScriptStart(id: number) {
    const element = waiting.get(id);
    if (element) element.ownerDocument!.currentScript = element;
  },
  hostScriptEnd(id: number, hasRun: number) {
    const element = waiting.get(id);
    if (!element) return;
    waiting.delete(id);
    element.ownerDocument!.currentScript = null;
    element.dispatchEvent(new Event(hasRun ? 'load' : 'error'));
    if (!waiting.size) finish();
  },
});
