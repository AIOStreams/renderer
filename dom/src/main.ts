import { playAnimations } from './animation';
import { showCanvases } from './canvas';
import { adoptPage, document, setHidden } from './document';
import { AnimationEvent, Event, EventTarget, MessageEvent, PromiseRejectionEvent, TransitionEvent, report } from './events';
import { checkFocus } from './focus';
import { noteScrolled, takeScrolled } from './geometry';
import { define, expose } from './host';
import { parseHtml } from './html';
import { checkField, keyboardClosed, watchFields } from './fields';
import './keyboard';
import { glideToTop } from './pointer';
import { setAddress } from './location';
import { tellObservers } from './observers';
import { afterScripts, runScript } from './scripts';
import { currentFrame, wake, wakeAt } from './tasks';
import { dropStrays, nodeOf } from './tree';
import { checkViewTransition } from './view-transition';
import { prefer } from './media';
import { resizeWindow, setUpWindow } from './window';
import { HTMLScriptElement } from './elements';
import type { Element } from './element';
import type { Node } from './tree';

watchFields();

const tellWindow = (event: Event) => EventTarget.prototype.dispatchEvent.call(globalThis, event);

/** The page's way to the app, like the one a web view's message listener has. */
class Port extends EventTarget {
  onmessage: unknown = null;
  postMessage(text: unknown) {
    host.post(String(text));
  }
}
const port = new Port();

function scriptsIn(node: Node): HTMLScriptElement[] {
  return node.childNodes.flatMap((child) => (child instanceof HTMLScriptElement ? [child] : scriptsIn(child)));
}

/** When animations need the page painted again. */
let nextFrame = Infinity;

expose({
  hostStart(address: string, portName: string, startScript: string, userAgent: string, language: string) {
    setAddress(address);
    setUpWindow(userAgent, language);
    define(portName, port);
    const page = host.read('index.html');
    if (!page) return host.log('there is no index.html');
    parseHtml(host.decode(page), document);
    adoptPage();
    (0, eval)(startScript);
    const scripts = scriptsIn(document);
    for (const script of scripts.filter((s) => !s.hasAttribute('src'))) runScript(script);
    document.readyState = 'interactive';
    for (const script of scripts.filter((s) => s.hasAttribute('src'))) runScript(script);
    afterScripts(() => {
      document.dispatchEvent(new Event('DOMContentLoaded', { bubbles: true }));
      document.readyState = 'complete';
      document.dispatchEvent(new Event('readystatechange'));
      tellWindow(new Event('load'));
    });
    wake();
  },

  hostMessage(text: string) {
    port.dispatchEvent(new MessageEvent('message', { data: text }));
  },

  hostKeyboardClosed() {
    keyboardClosed();
  },

  hostResize(width: number, height: number, ratio: number) {
    resizeWindow(width, height, ratio);
    wake();
  },

  hostScrollToTop() {
    glideToTop();
  },

  hostPrefer(reducedMotion: number, moreContrast: number) {
    prefer(reducedMotion === 1, moreContrast === 1);
  },

  hostVisibility(hidden: number) {
    setHidden(hidden === 1);
  },

  hostScrolled() {
    for (const element of takeScrolled()) {
      const isPage = element === document.documentElement;
      (isPage ? document : element).dispatchEvent(new Event('scroll', { bubbles: isPage }));
    }
  },

  hostFramePaint() {
    checkField();
    nextFrame = playAnimations(currentFrame());
    showCanvases();
    dropStrays();
  },

  hostMoved(node: number, type: string, name: string) {
    const element = nodeOf(node) as Element | undefined;
    if (!element) return;
    if (type === 'scroll') return noteScrolled(element);
    const isAnimation = type.startsWith('animation');
    const Kind = isAnimation ? AnimationEvent : TransitionEvent;
    element.dispatchEvent(new Kind(type, { bubbles: true, [isAnimation ? 'animationName' : 'propertyName']: name }));
  },

  /** `next` is when styles need another frame, or less than nothing, and `clock` the time the frame was begun at. */
  hostFrameEnd(next: number, clock: number) {
    checkFocus();
    checkViewTransition();
    tellObservers();
    wakeAt(next < 0 ? nextFrame : Math.min(next, nextFrame), clock);
  },

  hostRejected(promise: Promise<unknown>, reason: unknown) {
    const event = new PromiseRejectionEvent('unhandledrejection', { promise, reason, cancelable: true });
    if (tellWindow(event) && (reason as Error)?.name !== 'AbortError') host.log(`unhandled: ${String((reason as Error)?.stack ?? reason).slice(0, 900)}`);
  },

  hostInspect(code: string) {
    let answer: unknown;
    try {
      answer = (0, eval)(code);
    } catch (e) {
      report(e, 'in what was sent');
      answer = String(e);
    }
    host.reply?.(typeof answer === 'string' ? answer : (JSON.stringify(answer, null, 1) ?? String(answer)));
  },
});
