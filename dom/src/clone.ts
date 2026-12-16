import { DOMException } from './exceptions';

export function structuredClone<T>(value: T, done = new Map<unknown, unknown>()): T {
  if (typeof value === 'function' || typeof value === 'symbol') throw new DOMException(`${String(value)} could not be cloned.`, 'DataCloneError');
  if (typeof value !== 'object' || !value) return value;
  if (done.has(value)) return done.get(value) as T;
  if (value instanceof Date) return new Date(value) as T;
  if (value instanceof RegExp) return new RegExp(value) as T;
  if (value instanceof ArrayBuffer) return value.slice(0) as T;
  if (ArrayBuffer.isView(value)) return (value as unknown as Uint8Array).slice() as T;
  const clone: unknown = value instanceof Map ? new Map() : value instanceof Set ? new Set() : Array.isArray(value) ? [] : {};
  done.set(value, clone);
  if (value instanceof Map) for (const [k, v] of value) (clone as Map<unknown, unknown>).set(structuredClone(k, done), structuredClone(v, done));
  else if (value instanceof Set) for (const v of value) (clone as Set<unknown>).add(structuredClone(v, done));
  else for (const [k, v] of Object.entries(value)) (clone as Record<string, unknown>)[k] = structuredClone(v, done);
  return clone as T;
}
