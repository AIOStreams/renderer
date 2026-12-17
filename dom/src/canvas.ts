/* A 2D canvas for reading pictures and drawing pixels, which is all that apps here use one for. */
import { Blob, toBase64 } from './data';
import { document } from './document';
import { HTMLCanvasElement, type HTMLImageElement } from './elements';
import { DOMException } from './exceptions';
import { expose } from './host';
import { loadPicture, type Picture } from './pictures';
import { wake } from './tasks';
import { URL } from './url';

export class ImageData {
  readonly data: Uint8ClampedArray;
  readonly width: number;
  readonly height: number;
  readonly colorSpace = 'srgb';
  constructor(a: number | Uint8ClampedArray, b: number, c?: number) {
    this.width = typeof a === 'number' ? a : b;
    this.height = typeof a === 'number' ? b : (c ?? a.length / 4 / b);
    this.data = typeof a === 'number' ? new Uint8ClampedArray(a * b * 4) : a;
  }
}

const waiting = new Map<number, (size: { width: number; height: number } | null) => void>();
let lastId = 0;

expose({
  hostBitmap(id: number, width: number, height: number) {
    waiting.get(id)?.(width ? { width, height } : null);
    waiting.delete(id);
  },
});

/** Pixels the host holds, or a copy of a canvas's. */
export class ImageBitmap {
  constructor(
    public width: number,
    public height: number,
    public id: number,
    public pixels: ImageData | null
  ) {}
  close() {
    if (this.id) host.closeBitmap(this.id);
    this.id = this.width = this.height = 0;
    this.pixels = null;
  }
}

type Source = Blob | ImageData | HTMLCanvasElement | HTMLImageElement;

const copyOf = (pixels: ImageData) => new ImageBitmap(pixels.width, pixels.height, 0, new ImageData(pixels.data.slice(), pixels.width));

export async function createImageBitmap(source: Source): Promise<ImageBitmap> {
  if (source instanceof ImageData) return copyOf(source);
  if (source instanceof HTMLCanvasElement) return copyOf(pixelsOf(source));
  let picture: Picture | null | undefined = source instanceof Blob ? source.picture : undefined;
  picture ??= await loadPicture(source instanceof Blob ? URL.createObjectURL(source) : source.src);
  const id = ++lastId;
  const size = picture && (await new Promise<{ width: number; height: number } | null>((resolve) => {
    waiting.set(id, resolve);
    host.openBitmap(id, picture.name);
  }));
  if (!size) throw new DOMException('The source image could not be decoded.', 'InvalidStateError');
  return new ImageBitmap(size.width, size.height, id, null);
}

const canvases = new WeakMap<HTMLCanvasElement, ImageData>();
const drawn = new Set<HTMLCanvasElement>();

function noteDrawn(canvas: HTMLCanvasElement): void {
  if (canvas.number) drawn.add(canvas);
  else canvas.onCopy = () => drawn.add(canvas);
  wake();
}

/** A canvas's pixels, cleared when its size changes. */
function pixelsOf(canvas: HTMLCanvasElement): ImageData {
  const { width, height } = canvas;
  let pixels = canvases.get(canvas);
  if (pixels?.width !== width || pixels.height !== height) {
    pixels = new ImageData(width, height);
    canvases.set(canvas, pixels);
  }
  return pixels;
}

/** Gives the host what was drawn since the last frame. */
export function showCanvases(): void {
  for (const canvas of drawn) {
    drawn.delete(canvas);
    if (!canvas.number) continue;
    const { width, height, data } = pixelsOf(canvas);
    canvas.picture = host.showCanvas(canvas.number, width, height, data);
  }
}

/** Part of some pixels, at another size by taking the nearest. */
function take(from: ImageData, x: number, y: number, width: number, height: number, toWidth = width, toHeight = height): ImageData {
  const to = new ImageData(toWidth, toHeight);
  const copy = (fromX: number, fromY: number, count: number, at: number) => {
    const start = (fromY * from.width + fromX) * 4;
    to.data.set(from.data.subarray(start, start + count * 4), at * 4);
  };
  for (let row = 0; row < toHeight; row++) {
    const fromRow = Math.floor(y + (row * height) / toHeight);
    if (width === toWidth) copy(x, fromRow, width, row * toWidth);
    else for (let i = 0; i < toWidth; i++) copy(Math.floor(x + (i * width) / toWidth), fromRow, 1, row * toWidth + i);
  }
  return to;
}

/** Laid out in the page, where its fonts are. */
function widthOf(text: string, font: string): number {
  const span = document.createElement('span');
  span.style.cssText = `position: absolute; visibility: hidden; white-space: pre; font: ${font}`;
  span.textContent = text;
  document.body.append(span);
  const { width } = span.getBoundingClientRect();
  span.remove();
  return width;
}

export class CanvasRenderingContext2D {
  imageSmoothingEnabled = true;
  imageSmoothingQuality = 'low';
  font = '10px sans-serif';
  constructor(readonly canvas: HTMLCanvasElement) {}
  measureText(text: string) {
    return { width: widthOf(text, this.font) };
  }
  createImageData(width: number, height: number) {
    return new ImageData(width, height);
  }
  getImageData(x: number, y: number, width: number, height: number) {
    return take(pixelsOf(this.canvas), x, y, width, height);
  }
  putImageData(from: ImageData, x: number, y: number) {
    const to = pixelsOf(this.canvas);
    const width = Math.min(from.width, to.width - x);
    for (let row = 0; row < Math.min(from.height, to.height - y); row++) {
      const start = row * from.width * 4;
      to.data.set(from.data.subarray(start, start + width * 4), ((y + row) * to.width + x) * 4);
    }
    noteDrawn(this.canvas);
  }
  clearRect(x: number, y: number, width: number, height: number) {
    this.putImageData(new ImageData(width, height), x, y);
  }
  drawImage(source: ImageBitmap | HTMLCanvasElement, ...args: number[]) {
    const { width, height } = source;
    const whole = [0, 0, width, height];
    const [x, y, partWidth, partHeight, toX, toY, toWidth = width, toHeight = height] = args.length > 4 ? args : [...whole, ...args];
    if (source instanceof ImageBitmap && source.id) {
      const rgba = host.readBitmap(source.id, x, y, partWidth, partHeight, toWidth, toHeight);
      if (rgba) this.putImageData(new ImageData(new Uint8ClampedArray(rgba.buffer as ArrayBuffer), toWidth), toX, toY);
      return;
    }
    const pixels = source instanceof ImageBitmap ? source.pixels : pixelsOf(source);
    if (pixels) this.putImageData(take(pixels, x, y, partWidth, partHeight, toWidth, toHeight), toX, toY);
  }
}

const contexts = new WeakMap<HTMLCanvasElement, CanvasRenderingContext2D>();
Object.assign(HTMLCanvasElement.prototype, {
  getContext(this: HTMLCanvasElement, kind: string) {
    if (kind !== '2d') return null;
    const context = contexts.get(this) ?? new CanvasRenderingContext2D(this);
    contexts.set(this, context);
    return context;
  },
  toDataURL(this: HTMLCanvasElement) {
    const { width, height, data } = pixelsOf(this);
    return `data:image/png;base64,${toBase64(host.encodePicture(width, height, data))}`;
  },
});
