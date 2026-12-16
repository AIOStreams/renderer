import { CloseEvent, Event, EventTarget, MessageEvent } from './events';
import { expose } from './host';

const CONNECTING = 0;
const OPEN = 1;
const CLOSING = 2;
const CLOSED = 3;
/** The code for a connection that ended without saying why. */
const ABNORMAL = 1006;

const sockets = new Map<number, WebSocket>();
let lastId = 0;

export class WebSocket extends EventTarget {
  static readonly CONNECTING = CONNECTING;
  static readonly OPEN = OPEN;
  static readonly CLOSING = CLOSING;
  static readonly CLOSED = CLOSED;

  readyState = CONNECTING;
  readonly url: string;
  readonly #id = ++lastId;
  constructor(url: unknown) {
    super();
    this.url = String(url);
    sockets.set(this.#id, this);
    host.connect(this.#id, this.url);
  }
  send(text: unknown) {
    if (this.readyState === OPEN) host.send(this.#id, String(text));
  }
  close() {
    if (this.readyState >= CLOSING) return;
    this.readyState = CLOSING;
    host.disconnect(this.#id);
  }
}

expose({
  hostSocket(id: number, type: 'open' | 'message' | 'close', data?: string) {
    const socket = sockets.get(id);
    if (!socket) return;
    if (type === 'message') return socket.dispatchEvent(new MessageEvent(type, { data }));
    if (type === 'open') {
      socket.readyState = OPEN;
      return socket.dispatchEvent(new Event(type));
    }
    socket.readyState = CLOSED;
    sockets.delete(id);
    return socket.dispatchEvent(new CloseEvent(type, { code: ABNORMAL }));
  },
});
