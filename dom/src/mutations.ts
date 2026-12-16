import { run } from './tasks';
import type { Node } from './tree';

type Kind = 'childList' | 'attributes' | 'characterData';
interface Options {
  childList?: boolean;
  attributes?: boolean;
  characterData?: boolean;
  subtree?: boolean;
  attributeFilter?: string[];
  attributeOldValue?: boolean;
}
interface MutationRecord {
  type: Kind;
  target: Node;
  addedNodes: Node[];
  removedNodes: Node[];
  previousSibling: Node | null;
  nextSibling: Node | null;
  attributeName: string | null;
  oldValue: string | null;
}

const observers = new Set<MutationObserver>();
let isDelivering = false;

/** Whether telling of changes is worth anything. */
export const isWatched = () => observers.size > 0;

export function changed(target: Node, type: Kind, details: Partial<MutationRecord>): void {
  for (const observer of observers) {
    const wants = ([node, options]: [Node, Options]) =>
      options[type] &&
      (node === target || (options.subtree && node.contains(target))) &&
      !(details.attributeName && options.attributeFilter && !options.attributeFilter.includes(details.attributeName));
    if (![...observer.watched].some(wants)) continue;
    observer.records.push({ type, target, addedNodes: [], removedNodes: [], previousSibling: null, nextSibling: null, attributeName: null, oldValue: null, ...details });
    if (isDelivering) continue;
    isDelivering = true;
    void Promise.resolve().then(deliver);
  }
}

function deliver() {
  isDelivering = false;
  for (const observer of [...observers]) {
    const records = observer.takeRecords();
    if (records.length) run(observer.callback as never, [records, observer], 'in a MutationObserver');
  }
}

export class MutationObserver {
  readonly watched = new Map<Node, Options>();
  records: MutationRecord[] = [];
  constructor(readonly callback: (records: MutationRecord[], observer: MutationObserver) => void) {}
  observe(node: Node, options: Options) {
    this.watched.set(node, { ...options, attributes: options.attributes ?? !!(options.attributeFilter || options.attributeOldValue) });
    observers.add(this);
  }
  disconnect() {
    this.watched.clear();
    this.records = [];
    observers.delete(this);
  }
  takeRecords() {
    return this.records.splice(0);
  }
}
