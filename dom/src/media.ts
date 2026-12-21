import { Event, EventTarget } from './events';
import { HEIGHT, POINTER, RATIO, WIDTH } from './host';

const NUMBERS: Record<string, () => number> = {
  width: () => WIDTH,
  height: () => HEIGHT,
  'device-width': () => WIDTH,
  'device-height': () => HEIGHT,
  resolution: () => RATIO,
  'aspect-ratio': () => WIDTH / HEIGHT,
};
const POINTERS = ['none', 'coarse', 'fine'];
const HOVER = POINTER === 2 ? 'hover' : 'none';
const FEATURES: Record<string, string> = {
  hover: HOVER,
  'any-hover': HOVER,
  pointer: POINTERS[POINTER] ?? 'none',
  'any-pointer': POINTERS[POINTER] ?? 'none',
  'prefers-color-scheme': 'dark',
  'prefers-reduced-motion': 'no-preference',
  'prefers-contrast': 'no-preference',
  'display-mode': 'browser',
};
const COMPARISONS: Record<string, (a: number, b: number) => boolean> = {
  '<': (a, b) => a < b,
  '>': (a, b) => a > b,
  '<=': (a, b) => a <= b,
  '>=': (a, b) => a >= b,
};

function toNumber(value: string): number {
  const number = parseFloat(value);
  if (/r?em/.test(value)) return number * 16;
  if (/dpi/.test(value)) return number / 96;
  return value.includes('/') ? number / parseFloat(value.split('/')[1]) : number;
}

function hasFeature(text: string): boolean {
  const range = /^([\w-]+)\s*([<>]=?)\s*(.+)$/.exec(text);
  if (range) return COMPARISONS[range[2]](NUMBERS[range[1]](), toNumber(range[3]));
  const [name, value] = text.split(':').map((part) => part.trim());
  const bound = /^(min|max)-(.+)$/.exec(name);
  if (bound) return COMPARISONS[bound[1] === 'min' ? '>=' : '<='](NUMBERS[bound[2]](), toNumber(value));
  if (name === 'orientation') return value === (WIDTH > HEIGHT ? 'landscape' : 'portrait');
  return value === undefined ? !['none', 'no-preference'].includes(FEATURES[name] ?? 'none') : FEATURES[name] === value;
}

function matches(query: string): boolean {
  return query.split(',').some((one) => {
    const features = [...one.matchAll(/\(([^()]+)\)/g)].map((match) => hasFeature(match[1]));
    const isMatch = features.every(Boolean) && !/\bprint\b/.test(one);
    return /^\s*not\b/.test(one) ? !isMatch : isMatch;
  });
}

/** Of the window, until which answers hold. */
let changes = 0;
const heard = new Set<MediaQueryList>();

export class MediaQueryList extends EventTarget {
  #matches: boolean;
  #at = changes;
  constructor(readonly media: string) {
    super();
    this.#matches = matches(media);
  }
  get matches(): boolean {
    if (this.#at !== changes) {
      this.#at = changes;
      this.#matches = matches(this.media);
    }
    return this.#matches;
  }
  override addEventListener(...args: Parameters<EventTarget['addEventListener']>) {
    heard.add(this);
    super.addEventListener(...args);
  }
  addListener(listener: () => void) {
    this.addEventListener('change', listener);
  }
  removeListener(listener: () => void) {
    this.removeEventListener('change', listener);
  }
}

export function prefer(reducedMotion: boolean, moreContrast: boolean): void {
  FEATURES['prefers-reduced-motion'] = reducedMotion ? 'reduce' : 'no-preference';
  FEATURES['prefers-contrast'] = moreContrast ? 'more' : 'no-preference';
  tellMediaQueries();
}

export function tellMediaQueries(): void {
  const before = [...heard].map((list) => [list, list.matches] as const);
  changes++;
  for (const [list, matched] of before)
    if (list.matches !== matched) list.dispatchEvent(Object.assign(new Event('change'), { media: list.media, matches: list.matches }));
}
