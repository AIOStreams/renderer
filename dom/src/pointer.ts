import { document } from './document';
import { Event, MouseEvent, PointerEvent, Touch, TouchEvent, WheelEvent } from './events';
import { dragField, fieldAt, hideMenu, holdField, noteTap, tapField } from './fields';
import { Boost, velocityOf, type Fling, type Move } from './fling';
import { Metric, metricOf } from './geometry';
import { expose } from './host';
import { cancelAnimationFrame, clearTimeout, requestAnimationFrame, setTimeout, wake } from './tasks';
import { nodeOf, numberOf } from './tree';
import type { Element } from './element';
import type { HTMLInputElement } from './elements';

/** How far a finger moves before it scrolls, in CSS pixels. */
const SLOP = 8;
const LONG_PRESS_MS = 500;
const TO_TOP_MS = 300;
/** How many of a finger's movements its speed is taken from at most. */
const MOVES = 20;

interface Pointer {
  pointerId: number;
  kind: string;
  x: number;
  y: number;
  buttons: number;
  /** The one that changed, as `MouseEvent.button` has it, else -1. */
  button: number;
  over: Element | null;
  pressed: Element | null;
  captured: Element | null;
  from: [number, number];
  last: [number, number];
  canClick: boolean;
  canScroll: boolean;
  hasLeftSlop: boolean;
  /** Whether the press gets mouse events too, which a prevented `pointerdown` takes away from a finger. */
  hasMouseEvents: boolean;
  scroller: Element | null;
  isAcross: boolean;
  moves: Move[];
  longPress: number;
  field: HTMLInputElement | null;
  wasFocused: boolean;
}

const pointers = new Map<number, Pointer>();
/** A fling, or a glide that has none. */
let fling: { of: Fling | null; frame: number } | null = null;
const boost = new Boost();
/** When what is being handled happened. */
let time = 0;

const root = () => document.documentElement as unknown as Element;
const isTouch = (p: Pointer) => p.kind === 'touch';

function place(x: number, y: number) {
  const page = root();
  return { clientX: x, clientY: y, pageX: x + page.scrollLeft, pageY: y + page.scrollTop, screenX: x, screenY: y, view: globalThis, composed: true };
}

const at = (p: Pointer) => place(p.x, p.y);
const styleOf = (element: Element, property: string) => host.computedStyle(numberOf(element), property);

const STILL = new Set(['pointerenter', 'pointerleave', 'mouseenter', 'mouseleave']);
const UNCANCELABLE = new Set([...STILL, 'pointercancel', 'gotpointercapture', 'lostpointercapture']);

function pointerEvent(type: string, p: Pointer, more: object = {}) {
  return new PointerEvent(type, {
    ...at(p),
    pointerId: p.pointerId,
    pointerType: p.kind,
    isPrimary: true,
    pressure: p.buttons ? 0.5 : 0,
    button: p.button,
    buttons: p.buttons,
    bubbles: !STILL.has(type),
    cancelable: !UNCANCELABLE.has(type),
    ...more,
  });
}

function mouseEvent(type: string, p: Pointer, more: object = {}) {
  const button = Math.max(0, p.button);
  return new MouseEvent(type, { ...at(p), button, buttons: p.buttons, detail: 1, bubbles: !STILL.has(type), cancelable: !STILL.has(type), ...more });
}

function touchEvent(type: string, p: Pointer, cancelable = true) {
  const own = new Touch({ identifier: p.pointerId, target: p.pressed, ...at(p) });
  const active = [...pointers.values()].filter((other) => isTouch(other) && other.pressed && other !== p);
  const touches = active.map((other) => new Touch({ identifier: other.pointerId, target: other.pressed, ...at(other) }));
  if (type !== 'touchend' && type !== 'touchcancel') touches.push(own);
  const targetTouches = touches.filter((touch) => touch.target === p.pressed);
  return new TouchEvent(type, { touches, targetTouches, changedTouches: [own], view: globalThis, bubbles: true, cancelable, composed: true });
}

function fire(target: Element, event: Event): boolean {
  event.isTrusted = true;
  return target.dispatchEvent(event);
}

function ancestors(element: Element | null): Element[] {
  const all: Element[] = [];
  for (let at = element; at; at = at.parentElement) all.push(at);
  return all;
}

function shared(a: Element | null, b: Element | null): Element | null {
  const ofA = new Set(ancestors(a));
  return ancestors(b).find((at) => ofA.has(at)) ?? null;
}

function moveOver(p: Pointer, next: Element | null, withMouse: boolean) {
  const last = p.over;
  if (last === next) return;
  p.over = next;
  const common = shared(last, next);
  const below = (from: Element | null) => ancestors(from).slice(0, common ? ancestors(from).indexOf(common) : undefined);
  if (last?.isConnected) {
    fire(last, pointerEvent('pointerout', p, { relatedTarget: next }));
    if (withMouse) fire(last, mouseEvent('mouseout', p, { relatedTarget: next }));
    for (const left of below(last)) {
      fire(left, pointerEvent('pointerleave', p, { relatedTarget: next }));
      if (withMouse) fire(left, mouseEvent('mouseleave', p, { relatedTarget: next }));
    }
  }
  if (!next) return;
  fire(next, pointerEvent('pointerover', p, { relatedTarget: last }));
  if (withMouse) fire(next, mouseEvent('mouseover', p, { relatedTarget: last }));
  for (const entered of below(next).reverse()) {
    fire(entered, pointerEvent('pointerenter', p, { relatedTarget: last }));
    if (withMouse) fire(entered, mouseEvent('mouseenter', p, { relatedTarget: last }));
  }
}

const FOCUSABLE = 'a[href], area[href], button, input, select, textarea, summary, [tabindex], [contenteditable]';

function focusFor(target: Element) {
  const focusable = target.closest(FOCUSABLE) as (Element & { focus(o?: object): void }) | null;
  if (focusable) focusable.focus({ preventScroll: true });
  else (document.activeElement as Element & { blur?(): void }).blur?.();
}

function click(target: Element, p: Pointer) {
  if ((target as { disabled?: boolean }).disabled) return;
  if (fire(target, mouseEvent('click', p, { button: 0, buttons: 0 }))) target.ownerDocument!.activate(target);
}

function stopFling(): Fling | null {
  const stopped = fling?.of ?? null;
  if (fling) cancelAnimationFrame(fling.frame);
  fling = null;
  return stopped;
}

function press(p: Pointer, target: Element) {
  const stopped = stopFling();
  if (stopped && isTouch(p)) boost.stop(stopped, time);
  p.pressed = target;
  p.field = fieldAt(target);
  p.wasFocused = !!p.field && document.activeElement === p.field;
  hideMenu();
  p.from = p.last = [p.x, p.y];
  // A finger that stops a fling does nothing else.
  p.canClick = !stopped || !isTouch(p);
  p.canScroll = isTouch(p);
  p.hasLeftSlop = false;
  p.scroller = null;
  p.moves = [[time, p.x, p.y]];
  moveOver(p, target, !isTouch(p));
  p.hasMouseEvents = fire(target, pointerEvent('pointerdown', p));
  if (isTouch(p)) {
    if (!fire(target, touchEvent('touchstart', p))) p.canClick = p.canScroll = false;
    p.longPress = setTimeout(() => longPress(p), LONG_PRESS_MS);
  } else if (p.hasMouseEvents && fire(target, mouseEvent('mousedown', p))) {
    noteTap();
    focusFor(target);
    if (p.field && document.activeElement === p.field) tapField(p.field, p.x, p.y, p.wasFocused, false);
  }
}

function longPress(p: Pointer) {
  if (!p.pressed || p.scroller || !p.canClick) return;
  p.canClick = false;
  if (fire(p.pressed, mouseEvent('contextmenu', p, { button: 0 })) && p.field) holdField(p.field, p.x, p.y);
}

function move(p: Pointer, target: Element) {
  if (!isTouch(p)) {
    moveOver(p, target, true);
    fire(target, pointerEvent('pointermove', p));
    fire(target, mouseEvent('mousemove', p));
    if (p.field && p.pressed && p.buttons & 1) dragField(p.field, p.x, p.y);
    return;
  }
  const pressed = p.pressed;
  if (!pressed) return;
  p.moves.push([time, p.x, p.y]);
  if (p.moves.length > MOVES) p.moves.shift();
  if (p.scroller) {
    scrollWith(p);
    fire(pressed, touchEvent('touchmove', p, false));
    return;
  }
  fire(p.captured ?? pressed, pointerEvent('pointermove', p));
  if (!p.hasLeftSlop && Math.hypot(p.x - p.from[0], p.y - p.from[1]) > SLOP) {
    p.hasLeftSlop = true;
    p.canClick = false;
    clearTimeout(p.longPress);
  }
  if (!p.hasLeftSlop && p.canScroll) return;
  if (!fire(pressed, touchEvent('touchmove', p))) p.canScroll = false;
  if (p.canScroll && !p.captured) startScroll(p, pressed);
  if (p.scroller) scrollWith(p);
}

function startScroll(p: Pointer, pressed: Element) {
  const [dx, dy] = [p.x - p.from[0], p.y - p.from[1]];
  const isAcross = Math.abs(dx) > Math.abs(dy);
  const scroller = scrollerOf(pressed, isAcross ? -dx : 0, isAcross ? 0 : -dy);
  if (!scroller || !canPan(pressed, isAcross)) return;
  p.scroller = scroller;
  p.isAcross = isAcross;
  p.last = [p.x, p.y];
  host.cancelPointer();
  fire(pressed, pointerEvent('pointercancel', p));
  moveOver(p, null, false);
}

function scrollWith(p: Pointer) {
  const scroller = p.scroller!;
  const [dx, dy] = [p.last[0] - p.x, p.last[1] - p.y];
  if (p.isAcross) scroller.scrollLeft += dx;
  else scroller.scrollTop += dy;
  boost.drag(p.isAcross ? [dx, 0] : [0, dy], time);
  p.last = [p.x, p.y];
}

function scrollerOf(from: Element, dx: number, dy: number): Element | null {
  for (let at: Element | null = from; at && at !== root() && at.localName !== 'body'; at = at.parentElement) {
    if (/auto|scroll/.test(styleOf(at, dx ? 'overflow-x' : 'overflow-y')) && hasRoom(at, dx, dy)) return at;
  }
  const page = root();
  return hasRoom(page, dx, dy) ? page : null;
}

function hasRoom(box: Element, dx: number, dy: number): boolean {
  const [position, min, size, view] = dx
    ? [box.scrollLeft, metricOf(box, Metric.ScrollLeftMin), box.scrollWidth, box.clientWidth]
    : [box.scrollTop, metricOf(box, Metric.ScrollTopMin), box.scrollHeight, box.clientHeight];
  return size > view && ((dx || dy) > 0 ? position < min + size - view - 1 : position > min);
}

function canPan(from: Element, isAcross: boolean): boolean {
  return ancestors(from).every((at) => {
    const action = styleOf(at, 'touch-action');
    if (action === 'none') return false;
    if (action === 'pan-x') return isAcross;
    if (action === 'pan-y') return !isAcross;
    return true;
  });
}

function startFling(p: Pointer) {
  const [vx, vy] = velocityOf(p.moves, time);
  const of = boost.start(p.isAcross ? [-vx, 0] : [0, -vy], p.moves[p.moves.length - 1][0]);
  if (!of) return;
  const { scroller, isAcross } = p;
  const position = () => (isAcross ? scroller!.scrollLeft : scroller!.scrollTop);
  const start = position();
  let last = start;
  const step = (now: number) => {
    const { x, y, isOver } = of.at(now);
    const to = start + (isAcross ? x : y);
    if (isAcross) scroller!.scrollLeft = to;
    else scroller!.scrollTop = to;
    // Something else has scrolled it, or it is at its end.
    const isHeld = Math.abs(position() - to) > 1 && position() === last;
    last = position();
    fling = isOver || isHeld ? null : { of, frame: requestAnimationFrame(step) };
  };
  fling = { of, frame: requestAnimationFrame(step) };
}

function lift(p: Pointer, target: Element) {
  clearTimeout(p.longPress);
  const pressed = p.pressed;
  p.pressed = null;
  if (isTouch(p)) {
    pointers.delete(p.pointerId);
    if (!pressed) return;
    if (p.scroller) {
      startFling(p);
      fire(pressed, touchEvent('touchend', p, false));
      return;
    }
    fire(p.captured ?? pressed, pointerEvent('pointerup', p));
    const isTap = fire(pressed, touchEvent('touchend', p)) && p.canClick;
    moveOver(p, null, false);
    endCapture(p);
    if (!isTap) return;
    noteTap();
    if (p.hasMouseEvents) {
      const pressing = { button: 0, buttons: 1 };
      if (fire(pressed, mouseEvent('mousedown', p, pressing))) focusFor(pressed);
      fire(pressed, mouseEvent('mouseup', p, { button: 0, buttons: 0 }));
    }
    click(pressed, p);
    if (p.field && document.activeElement === p.field) tapField(p.field, p.x, p.y, p.wasFocused, true);
    return;
  }
  fire(target, pointerEvent('pointerup', p));
  fire(target, mouseEvent('mouseup', p));
  endCapture(p);
  if (!pressed) return;
  if (p.button === 2) fire(target, mouseEvent('contextmenu', p));
  else if (p.button === 0 && p.canClick) {
    const clicked = shared(pressed, target);
    if (clicked) click(clicked, p);
  }
}

function end(p: Pointer, isCancelled: boolean) {
  clearTimeout(p.longPress);
  if (isCancelled && p.pressed) {
    fire(p.captured ?? p.pressed, pointerEvent('pointercancel', p));
    if (isTouch(p)) fire(p.pressed, touchEvent('touchcancel', p, false));
  }
  p.pressed = null;
  moveOver(p, null, !isTouch(p));
  endCapture(p);
  pointers.delete(p.pointerId);
}

function endCapture(p: Pointer) {
  const captured = p.captured;
  if (!captured) return;
  p.captured = null;
  if (captured.isConnected) fire(captured, pointerEvent('lostpointercapture', p));
}

function pointerOf(pointerId: number, kind: string): Pointer {
  const known = pointers.get(pointerId);
  if (known) return known;
  const p: Pointer = {
    pointerId,
    kind,
    x: 0,
    y: 0,
    buttons: 0,
    button: -1,
    over: null,
    pressed: null,
    captured: null,
    from: [0, 0],
    last: [0, 0],
    canClick: false,
    canScroll: false,
    hasLeftSlop: false,
    hasMouseEvents: true,
    scroller: null,
    isAcross: false,
    moves: [],
    longPress: 0,
    field: null,
    wasFocused: false,
  };
  pointers.set(pointerId, p);
  return p;
}

/** By `PointerEvent.buttons`, what `MouseEvent.button` calls each. */
const BUTTONS: Record<number, number> = { 1: 0, 2: 2, 4: 1 };

export function capture(element: Element, pointerId: number) {
  const p = pointers.get(pointerId);
  if (!p?.pressed || p.captured === element) return;
  endCapture(p);
  p.captured = element;
  fire(element, pointerEvent('gotpointercapture', p));
}

export function release(element: Element, pointerId: number) {
  const p = pointers.get(pointerId);
  if (p?.captured === element) endCapture(p);
}

export const hasCapture = (element: Element, pointerId: number) => pointers.get(pointerId)?.captured === element;

export function glideToTop(): void {
  stopFling();
  const page = root();
  const from = page.scrollTop;
  let began = -1;
  const step = (now: number) => {
    if (began < 0) began = now;
    const part = Math.min(1, (now - began) / TO_TOP_MS);
    page.scrollTop = from * (1 - part) ** 3;
    fling = part < 1 ? { of: null, frame: requestAnimationFrame(step) } : null;
  };
  fling = { of: null, frame: requestAnimationFrame(step) };
}

expose({
  hostPointer(id: number, kind: string, phase: string, x: number, y: number, buttons: number, node: number, at: number) {
    time = at;
    const p = pointerOf(kind === 'mouse' ? 1 : id + 2, kind);
    const changed = p.buttons ^ buttons;
    p.button = phase === 'down' || phase === 'up' ? (BUTTONS[changed] ?? 0) : -1;
    [p.x, p.y, p.buttons] = [x, y, buttons];
    const hit = (nodeOf(node) as Element | null) ?? root();
    const target = p.captured?.isConnected ? p.captured : hit;
    if (phase === 'down') press(p, target);
    else if (phase === 'move') move(p, target);
    else if (phase === 'up') lift(p, target);
    else end(p, phase === 'cancel');
    wake();
  },

  hostWheel(x: number, y: number, dx: number, dy: number, node: number) {
    const target = (nodeOf(node) as Element | null) ?? root();
    const event = new WheelEvent('wheel', { ...place(x, y), deltaX: dx, deltaY: dy, bubbles: true, cancelable: true });
    if (fire(target, event)) {
      stopFling();
      const scroller = scrollerOf(target, dx, dy);
      if (scroller) scroller.scrollBy(dx, dy);
    }
    wake();
  },
});
