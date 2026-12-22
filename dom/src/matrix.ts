import { DOMException } from './exceptions';

const NAMES = ['m11', 'm12', 'm13', 'm14', 'm21', 'm22', 'm23', 'm24', 'm31', 'm32', 'm33', 'm34', 'm41', 'm42', 'm43', 'm44'] as const;
const SHORT = { a: 0, b: 1, c: 4, d: 5, e: 12, f: 13 } as const;
type Name = (typeof NAMES)[number] | keyof typeof SHORT;
const PLACES = [...Object.entries(SHORT), ...NAMES.map((name, place) => [name, place] as const)] as [Name, number][];
const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];
const ONLY_3D = [2, 3, 6, 7, 8, 9, 10, 11, 14, 15];

type MatrixInit = Partial<Record<Name, number>> & { is2D?: boolean };
interface PointInit {
  x?: number;
  y?: number;
  z?: number;
  w?: number;
}
type Matrix = [values: number[], isFlat: boolean];

export class DOMPointReadOnly {
  constructor(
    public x = 0,
    public y = 0,
    public z = 0,
    public w = 1
  ) {}
  static fromPoint(point?: PointInit) {
    return new this(point?.x, point?.y, point?.z, point?.w);
  }
  matrixTransform(matrix?: MatrixInit) {
    return DOMMatrixReadOnly.fromMatrix(matrix).transformPoint(this);
  }
  toJSON() {
    const { x, y, z, w } = this;
    return { x, y, z, w };
  }
}
export class DOMPoint extends DOMPointReadOnly {}

const same = (a: number, b: number) => a === b || (a !== a && b !== b);
const radians = (degrees: number) => (degrees * Math.PI) / 180;

function fromList(list: number[]): Matrix {
  if (list.length === 16) return [list, false];
  if (list.length !== 6) throw new TypeError(`A matrix takes 6 or 16 numbers, not ${list.length}`);
  const [a, b, c, d, e, f] = list;
  return [[a, b, 0, 0, c, d, 0, 0, 0, 0, 1, 0, e, f, 0, 1], true];
}

function fromText(text: string): Matrix {
  if (!text) return [[...IDENTITY], true];
  const numbers = host.parseTransform(text);
  if (!numbers) throw new DOMException(`Failed to parse '${text}' as a transform list`, 'SyntaxError');
  return [numbers.slice(0, 16), numbers[16] === 1];
}

function fromInit(init: MatrixInit = {}): Matrix {
  const values = IDENTITY.map((value, place) => Number(init[NAMES[place]] ?? value));
  for (const [short, place] of Object.entries(SHORT)) {
    const given = init[short as keyof typeof SHORT];
    if (given === undefined) continue;
    const long = init[NAMES[place]];
    if (long !== undefined && !same(Number(given), Number(long))) throw new TypeError(`${short} and ${NAMES[place]} differ`);
    values[place] = Number(given);
  }
  const isFlat = ONLY_3D.every((place) => values[place] === IDENTITY[place]);
  if (init.is2D && !isFlat) throw new TypeError('A 2D matrix has only a to f');
  return [values, init.is2D ?? isFlat];
}

function product(a: number[], b: number[]): number[] {
  const out: number[] = [];
  for (let column = 0; column < 4; column++)
    for (let row = 0; row < 4; row++) {
      let sum = 0;
      for (let k = 0; k < 4; k++) sum += a[k * 4 + row] * b[column * 4 + k];
      out.push(sum);
    }
  return out;
}

const translation = (x: number, y: number, z: number) => [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, x, y, z, 1];
const scaling = (x: number, y: number, z: number) => [x, 0, 0, 0, 0, y, 0, 0, 0, 0, z, 0, 0, 0, 0, 1];
const skewing = (x: number, y: number) => [1, Math.tan(radians(y)), 0, 0, Math.tan(radians(x)), 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

function rotation(x: number, y: number, z: number, degrees: number): number[] {
  const length = Math.hypot(x, y, z);
  if (!length) return [...IDENTITY];
  [x, y, z] = [x / length, y / length, z / length];
  const half = radians(degrees) / 2;
  const [sc, sq] = [Math.sin(half) * Math.cos(half), Math.sin(half) ** 2];
  return [
    1 - 2 * (y * y + z * z) * sq,
    2 * (x * y * sq + z * sc),
    2 * (x * z * sq - y * sc),
    0,
    2 * (x * y * sq - z * sc),
    1 - 2 * (x * x + z * z) * sq,
    2 * (y * z * sq + x * sc),
    0,
    2 * (x * z * sq + y * sc),
    2 * (y * z * sq - x * sc),
    1 - 2 * (x * x + y * y) * sq,
    0,
    0,
    0,
    0,
    1,
  ];
}

function inverted(m: number[]): number[] | null {
  const [a00, a01, a02, a03, a10, a11, a12, a13, a20, a21, a22, a23, a30, a31, a32, a33] = m;
  const [b00, b01, b02] = [a00 * a11 - a01 * a10, a00 * a12 - a02 * a10, a00 * a13 - a03 * a10];
  const [b03, b04, b05] = [a01 * a12 - a02 * a11, a01 * a13 - a03 * a11, a02 * a13 - a03 * a12];
  const [b06, b07, b08] = [a20 * a31 - a21 * a30, a20 * a32 - a22 * a30, a20 * a33 - a23 * a30];
  const [b09, b10, b11] = [a21 * a32 - a22 * a31, a21 * a33 - a23 * a31, a22 * a33 - a23 * a32];
  const det = b00 * b11 - b01 * b10 + b02 * b09 + b03 * b08 - b04 * b07 + b05 * b06;
  if (!det) return null;
  return [
    a11 * b11 - a12 * b10 + a13 * b09,
    a02 * b10 - a01 * b11 - a03 * b09,
    a31 * b05 - a32 * b04 + a33 * b03,
    a22 * b04 - a21 * b05 - a23 * b03,
    a12 * b08 - a10 * b11 - a13 * b07,
    a00 * b11 - a02 * b08 + a03 * b07,
    a32 * b02 - a30 * b05 - a33 * b01,
    a20 * b05 - a22 * b02 + a23 * b01,
    a10 * b10 - a11 * b08 + a13 * b06,
    a01 * b08 - a00 * b10 - a03 * b06,
    a30 * b04 - a31 * b02 + a33 * b00,
    a21 * b02 - a20 * b04 - a23 * b00,
    a11 * b07 - a10 * b09 - a12 * b06,
    a00 * b09 - a01 * b07 + a02 * b06,
    a31 * b01 - a30 * b03 - a32 * b00,
    a20 * b03 - a21 * b01 + a22 * b00,
  ].map((value) => value / det);
}

export interface DOMMatrixReadOnly extends Readonly<Record<Name, number>> {}
export class DOMMatrixReadOnly {
  protected values: number[];
  protected flat: boolean;

  constructor(init?: unknown) {
    // Anything not iterable, another matrix too, is read as its text.
    const isList = typeof init === 'object' && init !== null && Symbol.iterator in init;
    if (init === undefined) [this.values, this.flat] = [[...IDENTITY], true];
    else if (isList) [this.values, this.flat] = fromList(Array.from(init as Iterable<unknown>, Number));
    else [this.values, this.flat] = fromText(String(init));
  }
  static {
    for (const [name, place] of PLACES)
      Object.defineProperty(this.prototype, name, {
        configurable: true,
        enumerable: true,
        get(this: DOMMatrixReadOnly) {
          return this.values[place];
        },
      });
  }
  static fromMatrix(init?: MatrixInit) {
    const matrix = new this();
    [matrix.values, matrix.flat] = fromInit(init);
    return matrix;
  }
  static fromFloat32Array(array: Float32Array) {
    return new this(array);
  }
  static fromFloat64Array(array: Float64Array) {
    return new this(array);
  }
  protected copy() {
    const copy = new DOMMatrix();
    [copy.values, copy.flat] = [[...this.values], this.flat];
    return copy;
  }

  get is2D() {
    return this.flat;
  }
  get isIdentity() {
    return this.values.every((value, place) => value === IDENTITY[place]);
  }
  translate(...args: Parameters<DOMMatrix['translateSelf']>) {
    return this.copy().translateSelf(...args);
  }
  scale(...args: Parameters<DOMMatrix['scaleSelf']>) {
    return this.copy().scaleSelf(...args);
  }
  scaleNonUniform(scaleX = 1, scaleY = 1) {
    return this.copy().scaleSelf(scaleX, scaleY);
  }
  scale3d(...args: Parameters<DOMMatrix['scale3dSelf']>) {
    return this.copy().scale3dSelf(...args);
  }
  rotate(...args: Parameters<DOMMatrix['rotateSelf']>) {
    return this.copy().rotateSelf(...args);
  }
  rotateFromVector(...args: Parameters<DOMMatrix['rotateFromVectorSelf']>) {
    return this.copy().rotateFromVectorSelf(...args);
  }
  rotateAxisAngle(...args: Parameters<DOMMatrix['rotateAxisAngleSelf']>) {
    return this.copy().rotateAxisAngleSelf(...args);
  }
  skewX(sx?: number) {
    return this.copy().skewXSelf(sx);
  }
  skewY(sy?: number) {
    return this.copy().skewYSelf(sy);
  }
  multiply(other?: MatrixInit) {
    return this.copy().multiplySelf(other);
  }
  flipX() {
    return this.copy().multiplySelf({ a: -1 });
  }
  flipY() {
    return this.copy().multiplySelf({ d: -1 });
  }
  inverse() {
    return this.copy().invertSelf();
  }
  transformPoint(point: PointInit = {}) {
    const { x = 0, y = 0, z = 0, w = 1 } = point;
    const m = this.values;
    return new DOMPoint(
      m[0] * x + m[4] * y + m[8] * z + m[12] * w,
      m[1] * x + m[5] * y + m[9] * z + m[13] * w,
      m[2] * x + m[6] * y + m[10] * z + m[14] * w,
      m[3] * x + m[7] * y + m[11] * z + m[15] * w
    );
  }
  toFloat32Array() {
    return new Float32Array(this.values);
  }
  toFloat64Array() {
    return new Float64Array(this.values);
  }
  toJSON() {
    const values = Object.fromEntries(PLACES.map(([name, place]) => [name, this.values[place]]));
    return { ...values, is2D: this.is2D, isIdentity: this.isIdentity };
  }
  toString() {
    if (!this.values.every(Number.isFinite)) throw new DOMException('A matrix with infinite or NaN numbers has no text', 'InvalidStateError');
    const shown = this.flat ? Object.values(SHORT).map((place) => this.values[place]) : this.values;
    return `${this.flat ? 'matrix' : 'matrix3d'}(${shown.join(', ')})`;
  }
}

export class DOMMatrix extends DOMMatrixReadOnly {
  static {
    for (const [name, place] of PLACES)
      Object.defineProperty(this.prototype, name, {
        configurable: true,
        enumerable: true,
        get(this: DOMMatrix) {
          return this.values[place];
        },
        set(this: DOMMatrix, value: unknown) {
          this.values[place] = Number(value);
          if (ONLY_3D.includes(place) && this.values[place] !== IDENTITY[place]) this.flat = false;
        },
      });
  }
  #post(values: number[], isFlat: boolean) {
    this.values = product(this.values, values);
    this.flat &&= isFlat;
    return this;
  }

  multiplySelf(other?: MatrixInit) {
    return this.#post(...fromInit(other));
  }
  preMultiplySelf(other?: MatrixInit) {
    const [values, isFlat] = fromInit(other);
    this.values = product(values, this.values);
    this.flat &&= isFlat;
    return this;
  }
  translateSelf(tx = 0, ty = 0, tz = 0) {
    return this.#post(translation(tx, ty, tz), tz === 0);
  }
  scaleSelf(scaleX = 1, scaleY = scaleX, scaleZ = 1, originX = 0, originY = 0, originZ = 0) {
    this.translateSelf(originX, originY, originZ).#post(scaling(scaleX, scaleY, scaleZ), scaleZ === 1);
    return this.translateSelf(-originX, -originY, -originZ);
  }
  scale3dSelf(scale = 1, originX = 0, originY = 0, originZ = 0) {
    this.translateSelf(originX, originY, originZ).#post(scaling(scale, scale, scale), scale === 1);
    return this.translateSelf(-originX, -originY, -originZ);
  }
  rotateSelf(rotX = 0, rotY?: number, rotZ?: number) {
    // A single angle turns it about z.
    if (rotY === undefined && rotZ === undefined) [rotX, rotY, rotZ] = [0, 0, rotX];
    rotY ??= 0;
    rotZ ??= 0;
    return this.#post(rotation(0, 0, 1, rotZ), true)
      .#post(rotation(0, 1, 0, rotY), rotY === 0)
      .#post(rotation(1, 0, 0, rotX), rotX === 0);
  }
  rotateFromVectorSelf(x = 0, y = 0) {
    const degrees = x === 0 && y === 0 ? 0 : (Math.atan2(y, x) * 180) / Math.PI;
    return this.#post(rotation(0, 0, 1, degrees), true);
  }
  rotateAxisAngleSelf(x = 0, y = 0, z = 0, angle = 0) {
    return this.#post(rotation(x, y, z, angle), x === 0 && y === 0);
  }
  skewXSelf(sx = 0) {
    return this.#post(skewing(sx, 0), true);
  }
  skewYSelf(sy = 0) {
    return this.#post(skewing(0, sy), true);
  }
  invertSelf() {
    const inverse = inverted(this.values);
    if (inverse) this.values = inverse;
    else [this.values, this.flat] = [IDENTITY.map(() => NaN), false];
    return this;
  }
  setMatrixValue(text: string) {
    [this.values, this.flat] = fromText(String(text));
    return this;
  }
}
