/* How a scroll goes on once the finger lets go: Chromium's VelocityTracker and FlingBooster, then its MobileScroller's
 * curve or UIKit's, BSD-3-Clause, Copyright The Chromium Authors. Speeds are in CSS pixels a second, times in ms. */
import { FLING } from './host';

export type Vector = readonly [x: number, y: number];
/** When a finger was where. */
export type Move = readonly [time: number, x: number, y: number];

const SLOWEST = 50;
const FASTEST = 8000;

const UIKIT = 1;
const RATE = 0.998;
const LEFT_OVER = 0.5;

/** How far back a finger's movement counts, how long it rests before what came earlier doesn't, and before it has stopped. */
const HORIZON_MS = 100;
const PAUSE_MS = 40;
const STOPPED_MS = 80;

const FRICTION = 0.015;
const DECELERATION = Math.log(0.78) / Math.log(0.9);
const INFLEXION = 0.35;
const END_TENSION = 1;
const START_TENSION = 0.5;
/** Earth's gravity in inches, at 160 pixels to one. */
const RESISTANCE = FRICTION * 9.80665 * 39.37 * 160 * 0.84;
const SAMPLES = 100;

/** How soon a finger has to go on for a fling it stopped to count, and how fast it and that fling have to be. */
const BOOST_MS = 50;
const SLOWEST_BOOSTED = 350;
const SLOWEST_DRAG = 150;

const speedOf = ([x, y]: Vector) => Math.hypot(x, y);
const isSameWay = (a: Vector, b: Vector) => a[0] * b[0] + a[1] * b[1] > 0;

/** How far along a fling is at each hundredth of its time. */
const PROGRESS = (() => {
  const bezier = (at: number, first: number, second: number) => 3 * at * (1 - at) * ((1 - at) * first + at * second) + at ** 3;
  const [timeFirst, timeSecond] = [START_TENSION * INFLEXION, 1 - END_TENSION * (1 - INFLEXION)];
  const all: number[] = [];
  let low = 0;
  for (let i = 0; i < SAMPLES; i++) {
    let [from, to, at] = [low, 1, 0];
    for (let step = 0; step < 40; step++) {
      at = (from + to) / 2;
      if (bezier(at, timeFirst, timeSecond) > i / SAMPLES) to = at;
      else from = at;
    }
    low = from;
    all.push(bezier(at, START_TENSION, 1));
  }
  return [...all, 1];
})();

/** The slope at the last of these of the parabola closest to them all, or the line with only two. */
function slopeAtEnd(times: number[], values: number[]): number {
  const count = times.length;
  if (count < 2) return 0;
  const sum = (of: (i: number) => number) => times.reduce((all, _, i) => all + of(i), 0);
  const [t, v] = [times.map((time) => time - times[count - 1]), values.map((value) => value - values[count - 1])];
  const [s1, s2, s3, s4] = [1, 2, 3, 4].map((power) => sum((i) => t[i] ** power));
  const [v0, v1, v2] = [0, 1, 2].map((power) => sum((i) => v[i] * t[i] ** power));
  const spread = count * s2 - s1 * s1;
  if (!spread) return 0;
  const line = (count * v1 - s1 * v0) / spread;
  if (count === 2) return line;
  const determinant = count * (s2 * s4 - s3 * s3) - s1 * (s1 * s4 - s3 * s2) + s2 * (s1 * s3 - s2 * s2);
  if (Math.abs(determinant) < 1e-6) return line;
  return (count * (v1 * s4 - v2 * s3) - v0 * (s1 * s4 - s3 * s2) + s2 * (s1 * v2 - s2 * v1)) / determinant;
}

export function velocityOf(moves: readonly Move[], upAt: number): Vector {
  const last = moves[moves.length - 1];
  if (!last || upAt - last[0] > STOPPED_MS) return [0, 0];
  let first = moves.length - 1;
  while (first > 0 && last[0] - moves[first - 1][0] <= HORIZON_MS && moves[first][0] - moves[first - 1][0] <= PAUSE_MS) first--;
  const recent = moves.slice(first);
  const times = recent.map((move) => move[0]);
  const along = (axis: 1 | 2) =>
    1000 *
    slopeAtEnd(
      times,
      recent.map((move) => move[axis])
    );
  return [along(1), along(2)];
}

export interface Fling {
  readonly velocity: Vector;
  speed: number;
  /** How far it has come, and whether that is all. */
  at(now: number): { x: number; y: number; isOver: boolean };
}

class Spline implements Fling {
  readonly #distance: number;
  readonly #duration: number;
  speed: number;

  constructor(
    readonly velocity: Vector,
    readonly began: number
  ) {
    this.speed = speedOf(velocity);
    const decay = Math.log((INFLEXION * this.speed) / RESISTANCE);
    this.#duration = 1000 * Math.exp(decay / (DECELERATION - 1));
    this.#distance = RESISTANCE * Math.exp((DECELERATION / (DECELERATION - 1)) * decay);
  }

  at(now: number) {
    const part = Math.min(1, Math.max(0, (now - this.began) / this.#duration));
    const index = Math.min(SAMPLES - 1, Math.floor(part * SAMPLES));
    const slope = (PROGRESS[index + 1] - PROGRESS[index]) * SAMPLES;
    const covered = this.#distance * (PROGRESS[index] + (part - index / SAMPLES) * slope);
    this.speed = part < 1 ? (slope * this.#distance * 1000) / this.#duration : 0;
    const [x, y] = this.velocity.map((v) => (v / speedOf(this.velocity)) * covered);
    return { x, y, isOver: part === 1 };
  }
}

/** UIScrollView's: the speed falls to 0.998 of itself each ms, until less than half a pixel is left to go. */
class Decay implements Fling {
  readonly #first: number;
  readonly #duration: number;
  speed: number;

  constructor(
    readonly velocity: Vector,
    readonly began: number
  ) {
    this.speed = this.#first = speedOf(velocity);
    this.#duration = Math.max(0, Math.log((LEFT_OVER * -Math.log(RATE) * 1000) / this.#first) / Math.log(RATE));
  }

  at(now: number) {
    const time = Math.min(this.#duration, Math.max(0, now - this.began));
    const covered = ((this.#first / 1000) * (RATE ** time - 1)) / Math.log(RATE);
    this.speed = time < this.#duration ? this.#first * RATE ** time : 0;
    const [x, y] = this.velocity.map((v) => (v / this.#first) * covered);
    return { x, y, isOver: time === this.#duration };
  }
}

const flingOf = (velocity: Vector, began: number): Fling => (FLING === UIKIT ? new Decay(velocity, began) : new Spline(velocity, began));

/** Adds up flings that follow closely on each other: what a finger stopped goes on if it flings the same way at once. */
export class Boost {
  #stopped: Fling | null = null;
  #until = 0;
  #last = 0;

  stop(fling: Fling, now: number) {
    this.#stopped = fling;
    this.#until = now + BOOST_MS;
    this.#last = 0;
  }

  /** The finger goes on by this much, which is nothing as it starts to scroll. */
  drag(by: Vector, now: number) {
    if (!this.#stopped || !speedOf(by)) return;
    const elapsed = this.#last ? now - this.#last : 0;
    const isSlow = elapsed >= 1 && (speedOf(by) * 1000) / elapsed < SLOWEST_DRAG;
    if (now > this.#until || isSlow || !isSameWay(this.#stopped.velocity, by)) this.#stopped = null;
    [this.#last, this.#until] = [now, now + BOOST_MS];
  }

  /** The fling a finger leaves, if it was fast enough for one. */
  start(velocity: Vector, now: number, lag: number): Fling | null {
    const stopped = this.#stopped;
    this.#stopped = null;
    const speed = speedOf(velocity);
    if (speed < SLOWEST) return null;
    const limit = Math.min(1, FASTEST / speed);
    const [x, y] = [velocity[0] * limit, velocity[1] * limit];
    const isBoosted = stopped && now <= this.#until && Math.min(speed, stopped.speed) >= SLOWEST_BOOSTED && isSameWay(stopped.velocity, [x, y]);
    return flingOf(isBoosted ? [x + stopped.velocity[0], y + stopped.velocity[1]] : [x, y], now + lag);
  }
}
