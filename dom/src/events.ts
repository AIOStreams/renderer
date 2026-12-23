import { global } from './host';

type Listener = ((event: Event) => unknown) | { handleEvent(event: Event): unknown };
interface Options {
  capture?: boolean;
  once?: boolean;
  passive?: boolean;
  signal?: { aborted: boolean; addEventListener(type: 'abort', f: () => void, options: Options): void };
}
interface Entry {
  listener: Listener;
  capture: boolean;
  once: boolean;
  passive: boolean;
  isGone: boolean;
}

const LISTENERS = Symbol('listeners');

interface EventInit {
  bubbles?: boolean;
  cancelable?: boolean;
  composed?: boolean;
  [field: string]: unknown;
}

export class Event {
  static readonly NONE = 0;
  static readonly CAPTURING_PHASE = 1;
  static readonly AT_TARGET = 2;
  static readonly BUBBLING_PHASE = 3;

  readonly type: string;
  readonly bubbles: boolean;
  readonly cancelable: boolean;
  readonly composed: boolean;
  readonly timeStamp = host.now();
  isTrusted = false;
  defaultPrevented = false;
  target: EventTarget | null = null;
  currentTarget: EventTarget | null = null;
  eventPhase = 0;
  isStopped = false;
  isStoppedNow = false;
  isPassive = false;
  path: EventTarget[] = [];

  constructor(type: string, init?: EventInit) {
    this.type = String(type);
    this.bubbles = !!init?.bubbles;
    this.cancelable = !!init?.cancelable;
    this.composed = !!init?.composed;
  }
  get srcElement() {
    return this.target;
  }
  get returnValue() {
    return !this.defaultPrevented;
  }
  get cancelBubble() {
    return this.isStopped;
  }
  set cancelBubble(value) {
    if (value) this.isStopped = true;
  }
  preventDefault() {
    if (this.cancelable && !this.isPassive) this.defaultPrevented = true;
  }
  stopPropagation() {
    this.isStopped = true;
  }
  stopImmediatePropagation() {
    this.isStopped = this.isStoppedNow = true;
  }
  composedPath() {
    return this.path.slice();
  }
}

type EventClass = new (type: string, init?: EventInit) => Event;

/** A kind of event with more fields, by what each is when it isn't given. */
function kind<T extends object>(Base: EventClass, fields: T) {
  return class extends Base {
    constructor(type: string, init?: EventInit) {
      super(type, init);
      for (const name in fields) Object.assign(this, { [name]: init?.[name] ?? fields[name] });
    }
    getModifierState(name: string): boolean {
      return !!(this as unknown as Record<string, unknown>)[name === 'Control' ? 'ctrlKey' : `${name.toLowerCase()}Key`];
    }
  } as unknown as new (type: string, init?: EventInit) => Event & T;
}

const MODIFIERS = { ctrlKey: false, shiftKey: false, altKey: false, metaKey: false };
export const UIEvent = kind(Event, { detail: 0, view: null });
export const KeyboardEvent = kind(UIEvent, { ...MODIFIERS, key: '', code: '', location: 0, repeat: false, isComposing: false, keyCode: 0, which: 0, charCode: 0 });
export const MouseEvent = kind(UIEvent, { ...MODIFIERS, button: 0, buttons: 0, clientX: 0, clientY: 0, pageX: 0, pageY: 0, screenX: 0, screenY: 0, offsetX: 0, offsetY: 0, movementX: 0, movementY: 0, relatedTarget: null });
export const PointerEvent = kind(MouseEvent, { pointerId: 0, pointerType: '', isPrimary: false, pressure: 0, width: 1, height: 1 });
export const WheelEvent = kind(MouseEvent, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 });
export const TouchEvent = kind(UIEvent, { ...MODIFIERS, touches: [], targetTouches: [], changedTouches: [] });

export class Touch {
  readonly identifier: number = 0;
  readonly target: EventTarget | null = null;
  readonly clientX: number = 0;
  readonly clientY: number = 0;
  readonly pageX: number = 0;
  readonly pageY: number = 0;
  readonly screenX: number = 0;
  readonly screenY: number = 0;
  readonly radiusX = 1;
  readonly radiusY = 1;
  readonly rotationAngle = 0;
  readonly force = 0.5;
  constructor(init: Partial<Touch>) {
    Object.assign(this, init);
  }
}
export const DragEvent = kind(MouseEvent, { dataTransfer: null });
export const FocusEvent = kind(UIEvent, { relatedTarget: null });
export const InputEvent = kind(UIEvent, { data: null, inputType: '', isComposing: false });
export const CompositionEvent = kind(UIEvent, { data: '' });
export const CustomEvent = kind(Event, { detail: null });
export const TransitionEvent = kind(Event, { propertyName: '', elapsedTime: 0, pseudoElement: '' });
export const AnimationEvent = kind(Event, { animationName: '', elapsedTime: 0, pseudoElement: '' });
export const MessageEvent = kind(Event, { data: null, origin: '', source: null, ports: [] });
export const PopStateEvent = kind(Event, { state: null });
export const HashChangeEvent = kind(Event, { oldURL: '', newURL: '' });
export const StorageEvent = kind(Event, { key: null, newValue: null, oldValue: null, storageArea: null, url: '' });
export const ErrorEvent = kind(Event, { message: '', error: null, filename: '', lineno: 0, colno: 0 });
export const PromiseRejectionEvent = kind(Event, { promise: null, reason: undefined });
export const ProgressEvent = kind(Event, { lengthComputable: false, loaded: 0, total: 0 });
export const ClipboardEvent = kind(Event, { clipboardData: null });
export const CloseEvent = kind(Event, { code: 0, reason: '', wasClean: false });
export const MediaQueryListEvent = kind(Event, { media: '', matches: false });

let isReporting = false;

/** Logs an error nobody caught, and tells the window of it. */
export function report(error: unknown, where: string): void {
  host.log(`${where}: ${String((error as Error)?.stack ?? error).slice(0, 900)}`);
  if (isReporting) return;
  isReporting = true;
  const message = String((error as Error)?.message ?? error);
  EventTarget.prototype.dispatchEvent.call(globalThis, new ErrorEvent('error', { message, error, filename: where, cancelable: true }));
  isReporting = false;
}

const PASSIVE_BY_DEFAULT = new Set(['touchstart', 'touchmove', 'wheel', 'mousewheel']);

function isPassiveByDefault(target: EventTarget, type: string): boolean {
  if (!PASSIVE_BY_DEFAULT.has(type)) return false;
  const page = global.document as { documentElement?: unknown; body?: unknown } | undefined;
  return target === (global as unknown) || target === page || target === page?.documentElement || target === page?.body;
}

function listenersOf(target: EventTarget, type: string): Entry[] | undefined {
  return (target as unknown as { [LISTENERS]?: Map<string, Entry[]> })[LISTENERS]?.get(type);
}

function drop(target: EventTarget, type: string, entry: Entry) {
  entry.isGone = true;
  const all = listenersOf(target, type);
  const at = all?.indexOf(entry) ?? -1;
  if (at >= 0) all!.splice(at, 1);
}

function tell(target: EventTarget, event: Event, capture: boolean) {
  event.currentTarget = target;
  for (const entry of listenersOf(target, event.type)?.slice() ?? []) {
    if (entry.capture !== capture || entry.isGone) continue;
    if (entry.once) drop(target, event.type, entry);
    event.isPassive = entry.passive;
    try {
      if (typeof entry.listener === 'function') entry.listener.call(target, event);
      else entry.listener.handleEvent(event);
    } catch (e) {
      report(e, `in a ${event.type} listener`);
    }
    event.isPassive = false;
    if (event.isStoppedNow) return;
  }
  const own = capture ? null : (target as unknown as Record<string, unknown>)[`on${event.type}`];
  if (typeof own !== 'function') return;
  try {
    if (own.call(target, event) === false) event.preventDefault();
  } catch (e) {
    report(e, `in on${event.type}`);
  }
}

/** Its methods are the window's too, which scripts call without naming it. */
export class EventTarget {
  /** Where an event goes after this. */
  above?(event: Event): EventTarget | null;

  addEventListener(type: string, listener: Listener | null, options?: Options | boolean) {
    const target = (this ?? global) as EventTarget & { [LISTENERS]?: Map<string, Entry[]> };
    const given: Options = typeof options === 'object' && options ? options : { capture: !!options };
    const { capture = false, once = false, passive = isPassiveByDefault(target, type), signal } = given;
    if (!listener || signal?.aborted) return;
    const map: Map<string, Entry[]> = (target[LISTENERS] ??= new Map());
    const all = map.get(type) ?? [];
    map.set(type, all);
    if (all.some((e) => e.listener === listener && e.capture === capture)) return;
    const entry = { listener, capture, once, passive, isGone: false };
    all.push(entry);
    signal?.addEventListener('abort', () => drop(target, type, entry), { once: true });
  }

  removeEventListener(type: string, listener: Listener | null, options?: Options | boolean) {
    const target = (this ?? global) as EventTarget;
    const capture = typeof options === 'object' && options ? !!options.capture : !!options;
    const entry = listenersOf(target, type)?.find((e) => e.listener === listener && e.capture === capture);
    if (entry) drop(target, type, entry);
  }

  dispatchEvent(event: Event): boolean {
    const target = (this ?? global) as EventTarget;
    const path: EventTarget[] = [];
    for (let at: EventTarget | null | undefined = target; at; at = at.above?.(event)) path.push(at);
    event.target = target;
    event.path = path;
    event.isStopped = event.isStoppedNow = false;
    event.eventPhase = Event.CAPTURING_PHASE;
    for (let i = path.length - 1; i > 0 && !event.isStopped; i--) tell(path[i], event, true);
    event.eventPhase = Event.AT_TARGET;
    if (!event.isStopped) tell(target, event, true);
    if (!event.isStopped) tell(target, event, false);
    event.eventPhase = Event.BUBBLING_PHASE;
    if (event.bubbles) for (let i = 1; i < path.length && !event.isStopped; i++) tell(path[i], event, false);
    event.eventPhase = Event.NONE;
    event.currentTarget = null;
    return !event.defaultPrevented;
  }
}
