import { Blob, bytesOf } from './data';

interface ReadableController<T> {
  readonly desiredSize: number | null;
  enqueue(chunk: T): void;
  close(): void;
  error(reason?: unknown): void;
}
interface Source<T> {
  start?(controller: ReadableController<T>): unknown;
  pull?(controller: ReadableController<T>): unknown;
  cancel?(reason: unknown): unknown;
}
type Result<T> = { done: false; value: T } | { done: true; value: undefined };

export class ReadableStream<T = unknown> {
  readonly #source: Source<T>;
  readonly #controller: ReadableController<T>;
  readonly #chunks: T[] = [];
  readonly #reads: { resolve(result: Result<T>): void; reject(reason: unknown): void }[] = [];
  #state: 'readable' | 'closed' | 'errored' = 'readable';
  #reason: unknown;
  #isClosing = false;
  #isStarted = false;
  #isPulling = false;
  #pullAgain = false;
  #isLocked = false;

  constructor(source: Source<T> = {}) {
    this.#source = source;
    const stream = this;
    this.#controller = {
      get desiredSize() {
        return stream.#state === 'errored' ? null : stream.#state === 'closed' ? 0 : 1 - stream.#chunks.length;
      },
      enqueue: (chunk) => this.#enqueue(chunk),
      close: () => this.#close(),
      error: (reason) => this.#fail(reason),
    };
    new Promise((resolve) => resolve(source.start?.(this.#controller))).then(() => {
      this.#isStarted = true;
      this.#pull();
    }, (reason) => this.#fail(reason));
  }
  get locked() {
    return this.#isLocked;
  }
  getReader() {
    if (this.#isLocked) throw new TypeError('The stream is locked');
    this.#isLocked = true;
    let isReleased = false;
    return {
      read: () => (isReleased ? Promise.reject(new TypeError('The reader was released')) : this.#read()),
      cancel: (reason?: unknown) => this.#cancel(reason),
      releaseLock: () => {
        if (isReleased) return;
        isReleased = true;
        this.#isLocked = false;
        for (const read of this.#reads.splice(0)) read.reject(new TypeError('The reader was released'));
      },
    };
  }
  cancel(reason?: unknown) {
    return this.#isLocked ? Promise.reject(new TypeError('The stream is locked')) : this.#cancel(reason);
  }
  async pipeTo(destination: WritableStream<T>) {
    const reader = this.getReader();
    const writer = destination.getWriter();
    try {
      for (let next = await reader.read(); !next.done; next = await reader.read()) await writer.write(next.value);
      await writer.close();
    } catch (reason) {
      await Promise.allSettled([writer.abort(reason), reader.cancel(reason)]);
      throw reason;
    } finally {
      reader.releaseLock();
      writer.releaseLock();
    }
  }
  pipeThrough<O>(pair: { writable: WritableStream<T>; readable: ReadableStream<O> }) {
    this.pipeTo(pair.writable).catch(() => undefined);
    return pair.readable;
  }
  async *[Symbol.asyncIterator]() {
    const reader = this.getReader();
    try {
      for (let next = await reader.read(); !next.done; next = await reader.read()) yield next.value;
    } finally {
      reader.releaseLock();
    }
  }
  values() {
    return this[Symbol.asyncIterator]();
  }

  #read(): Promise<Result<T>> {
    if (this.#chunks.length) {
      const value = this.#chunks.shift() as T;
      if (this.#isClosing && !this.#chunks.length) this.#end();
      else this.#pull();
      return Promise.resolve({ done: false, value });
    }
    if (this.#state === 'closed') return Promise.resolve({ done: true, value: undefined });
    if (this.#state === 'errored') return Promise.reject(this.#reason);
    const result = new Promise<Result<T>>((resolve, reject) => this.#reads.push({ resolve, reject }));
    this.#pull();
    return result;
  }
  #pull() {
    const wanted = this.#isStarted && !this.#isClosing && this.#state === 'readable' && (this.#reads.length > 0 || !this.#chunks.length);
    if (!wanted || !this.#source.pull) return;
    if (this.#isPulling) {
      this.#pullAgain = true;
      return;
    }
    this.#isPulling = true;
    new Promise((resolve) => resolve(this.#source.pull?.(this.#controller))).then(() => {
      this.#isPulling = false;
      if (!this.#pullAgain) return;
      this.#pullAgain = false;
      this.#pull();
    }, (reason) => this.#fail(reason));
  }
  #enqueue(chunk: T) {
    if (this.#state !== 'readable' || this.#isClosing) throw new TypeError('The stream is closed');
    const read = this.#reads.shift();
    if (read) read.resolve({ done: false, value: chunk });
    else this.#chunks.push(chunk);
    this.#pull();
  }
  #close() {
    if (this.#state !== 'readable' || this.#isClosing) throw new TypeError('The stream is closed');
    this.#isClosing = true;
    if (!this.#chunks.length) this.#end();
  }
  #end() {
    this.#state = 'closed';
    for (const read of this.#reads.splice(0)) read.resolve({ done: true, value: undefined });
  }
  #fail(reason: unknown) {
    if (this.#state !== 'readable') return;
    this.#state = 'errored';
    this.#reason = reason;
    this.#chunks.length = 0;
    for (const read of this.#reads.splice(0)) read.reject(reason);
  }
  async #cancel(reason: unknown) {
    if (this.#state === 'errored') throw this.#reason;
    if (this.#state === 'closed') return;
    this.#chunks.length = 0;
    this.#end();
    await this.#source.cancel?.(reason);
  }
}

interface WritableController {
  error(reason?: unknown): void;
}
interface Sink<T> {
  start?(controller: WritableController): unknown;
  write?(chunk: T, controller: WritableController): unknown;
  close?(): unknown;
  abort?(reason: unknown): unknown;
}

export class WritableStream<T = unknown> {
  readonly #sink: Sink<T>;
  readonly #controller: WritableController = { error: (reason) => this.#fail(reason) };
  #chain: Promise<unknown>;
  #state: 'writable' | 'closing' | 'closed' | 'errored' = 'writable';
  #reason: unknown;
  #isLocked = false;

  constructor(sink: Sink<T> = {}) {
    this.#sink = sink;
    this.#chain = new Promise((resolve) => resolve(sink.start?.(this.#controller))).catch((reason) => this.#fail(reason));
  }
  get locked() {
    return this.#isLocked;
  }
  getWriter() {
    if (this.#isLocked) throw new TypeError('The stream is locked');
    this.#isLocked = true;
    const stream = this;
    return {
      ready: Promise.resolve(),
      get desiredSize() {
        return stream.#state === 'errored' ? null : stream.#state === 'writable' ? 1 : 0;
      },
      write: (chunk: T) => this.#write(chunk),
      close: () => this.#close(),
      abort: (reason?: unknown) => this.#abort(reason),
      releaseLock: () => void (this.#isLocked = false),
    };
  }
  close() {
    return this.#isLocked ? Promise.reject(new TypeError('The stream is locked')) : this.#close();
  }
  abort(reason?: unknown) {
    return this.#isLocked ? Promise.reject(new TypeError('The stream is locked')) : this.#abort(reason);
  }

  #then(step: () => unknown): Promise<void> {
    const done = this.#chain.then(() => {
      if (this.#state === 'errored') throw this.#reason;
      return step();
    });
    this.#chain = done.catch((reason) => this.#fail(reason));
    return done.then(() => undefined);
  }
  #write(chunk: T) {
    if (this.#state === 'errored') return Promise.reject(this.#reason);
    if (this.#state !== 'writable') return Promise.reject(new TypeError('The stream is closed'));
    return this.#then(() => this.#sink.write?.(chunk, this.#controller));
  }
  #close() {
    if (this.#state === 'errored') return Promise.reject(this.#reason);
    if (this.#state !== 'writable') return Promise.reject(new TypeError('The stream is closed'));
    this.#state = 'closing';
    return this.#then(async () => {
      await this.#sink.close?.();
      this.#state = 'closed';
    });
  }
  async #abort(reason: unknown) {
    if (this.#state === 'closed' || this.#state === 'errored') return;
    this.#fail(reason);
    await this.#chain;
    await this.#sink.abort?.(reason);
  }
  #fail(reason: unknown) {
    if (this.#state === 'closed' || this.#state === 'errored') return;
    this.#state = 'errored';
    this.#reason = reason;
  }
}

interface TransformController<O> {
  readonly desiredSize: number | null;
  enqueue(chunk: O): void;
  error(reason?: unknown): void;
}
interface Transformer<I, O> {
  start?(controller: TransformController<O>): unknown;
  transform?(chunk: I, controller: TransformController<O>): unknown;
  flush?(controller: TransformController<O>): unknown;
}

export class TransformStream<I = unknown, O = I> {
  readonly readable: ReadableStream<O>;
  readonly writable: WritableStream<I>;

  constructor(transformer: Transformer<I, O> = {}) {
    let output!: ReadableController<O>;
    let input!: WritableController;
    this.readable = new ReadableStream<O>({
      start: (controller) => void (output = controller),
      cancel: (reason) => input.error(reason),
    });
    const controller: TransformController<O> = {
      get desiredSize() {
        return output.desiredSize;
      },
      enqueue: (chunk) => output.enqueue(chunk),
      error: (reason) => {
        output.error(reason);
        input.error(reason);
      },
    };
    const failing = async (step: () => unknown) => {
      try {
        await step();
      } catch (reason) {
        output.error(reason);
        throw reason;
      }
    };
    this.writable = new WritableStream<I>({
      start: (writable) => {
        input = writable;
        return transformer.start?.(controller);
      },
      write: (chunk) => failing(() => (transformer.transform ? transformer.transform(chunk, controller) : controller.enqueue(chunk as unknown as O))),
      close: () => failing(async () => {
        await transformer.flush?.(controller);
        output.close();
      }),
      abort: (reason) => output.error(reason),
    });
  }
}

const FORMATS = ['deflate', 'deflate-raw', 'gzip'];

export class DecompressionStream extends TransformStream<ArrayBuffer | ArrayBufferView, Uint8Array> {
  constructor(format: string) {
    if (!FORMATS.includes(String(format))) throw new TypeError(`Unsupported compression format: '${format}'`);
    const parts: Uint8Array[] = [];
    super({
      transform(chunk) {
        if (!(chunk instanceof ArrayBuffer) && !ArrayBuffer.isView(chunk)) throw new TypeError('A chunk must be an ArrayBuffer or a view of one');
        parts.push(bytesOf(chunk).slice());
      },
      flush(controller) {
        const out = host.inflate(String(format), new Blob(parts).bytes);
        if (!out) throw new TypeError('The compressed data is corrupt');
        if (out.length) controller.enqueue(out);
      },
    });
  }
}

export async function readAll(stream: ReadableStream): Promise<Uint8Array> {
  const parts: Uint8Array[] = [];
  for await (const chunk of stream) {
    if (!(chunk instanceof Uint8Array)) throw new TypeError('A body must be made of Uint8Arrays');
    parts.push(chunk);
  }
  return new Blob(parts).bytes;
}
