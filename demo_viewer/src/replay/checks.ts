// Value checks for decoded JSON and archive contracts: size limits, combinators,
// and strict JSON scanning. Schema definitions live in validation.ts and
// manifestValidation.ts.

import {
  MAX_COLLECTION,
  MAX_DEPTH,
  MAX_ENTRY_BYTES,
  MAX_ENTRY_PATH_BYTES,
  MAX_SAFE_INTEGER,
  MAX_STRING_BYTES,
} from './limits.ts';

const UTF8_DECODER = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true });
const UTF8_ENCODER = new TextEncoder();
const UNSIGNED_ID_RE = /^(0|[1-9][0-9]*)$/;
const SIGNED_ID_RE = /^(0|-?[1-9][0-9]*)$/;
const ENTITY_KEY_RE = /^[1-9][0-9]*:(0|[1-9][0-9]*)$/;
const SCALAR_RE = /^(true|false|null|-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?)$/;
const SURROGATE_RE = /[\uD800-\uDFFF]/;
const LONE_SURROGATE_RE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/u;
export function requireValue(ok: unknown, message: string): asserts ok {
  if (!ok) throw new Error(message);
}
export type Check = (value: unknown) => void;
export const integer = (min = 0, max = MAX_SAFE_INTEGER): Check => value => requireValue(typeof value === 'number' && Number.isSafeInteger(value) && value >= min && value <= max, `Invalid integer: ${String(value)}`);
export const literal = (...values: unknown[]): Check => value => requireValue(values.includes(value), `Invalid value: ${String(value)}`);
export const nullable = (check: Check): Check => value => { if (value !== null) check(value); };
export const list = (check: Check): Check => value => {
  requireValue(Array.isArray(value) && value.length <= MAX_COLLECTION, 'Invalid array');
  (value as unknown[]).forEach(check);
};
export const object = (fields: Record<string, Check>, optional: string[] = []): Check => {
  const entries = Object.entries(fields);
  const optSet = new Set(optional);
  return value => {
    requireValue(value !== null && typeof value === 'object' && !Array.isArray(value), 'Expected object');
    for (const key of Object.keys(value)) requireValue(Object.hasOwn(fields, key), 'Unknown object field');
    for (const [key, check] of entries) {
      if (Object.hasOwn(value, key)) check((value as Record<string, unknown>)[key]);
      else requireValue(optSet.has(key), `Missing field: ${key}`);
    }
  };
};
export const text: Check = value => {
  requireValue(typeof value === 'string' && ((value as string).length * 3 <= MAX_STRING_BYTES || UTF8_ENCODER.encode(value as string).length <= MAX_STRING_BYTES) && !(SURROGATE_RE.test(value as string) && LONE_SURROGATE_RE.test(value as string)), 'Invalid text');
};
export const id = (signed = false): Check => value => {
  requireValue(typeof value === 'string' && (signed ? SIGNED_ID_RE : UNSIGNED_ID_RE).test(value) && (value as string).length <= 20, 'Invalid decimal ID');
  const text = value as string;
  if (text.length >= (signed ? 19 : 20)) {
    const n = BigInt(text);
    requireValue(n >= (signed ? -(1n << 63n) : 0n) && n <= (signed ? (1n << 63n) - 1n : (1n << 64n) - 1n), 'ID outside 64-bit range');
  }
};
/** Canonical unsigned decimal string in the 32-bit range. */
export const u32Id: Check = value => {
  requireValue(typeof value === 'string' && UNSIGNED_ID_RE.test(value) && (value as string).length <= 10, 'Invalid u32 decimal ID');
  if ((value as string).length === 10) requireValue(BigInt(value as string) <= 0xFFFF_FFFFn, 'ID outside 32-bit range');
};
export const entityKey: Check = value => {
  requireValue(typeof value === 'string' && ENTITY_KEY_RE.test(value), 'Invalid entity key');
  const text = value as string;
  if (text.length <= 16) return;
  const [network, generation] = text.split(':');
  id()(network); integer()(Number(generation));
};
/** True when a number is finite and rounds to a finite float32. */
export function isFloat32(value: number): boolean {
  return Number.isFinite(value) && Number.isFinite(Math.fround(value));
}
export const float: Check = value => requireValue(typeof value === 'number' && isFloat32(value), 'Invalid float');
export const vector = (length: number): Check => value => { list(float)(value); requireValue(Array.isArray(value) && value.length === length, 'Invalid vector'); };
/** Vector whose components may each be null; the vector itself stays non-null. */
const sparseVector = (length: number): Check => value => { list(nullable(float))(value); requireValue(Array.isArray(value) && value.length === length, 'Invalid vector'); };
export const safe = integer();
export const i32 = integer(-2_147_483_648, 2_147_483_647);
export const u32 = integer(0, 4_294_967_295);
export const bool = literal(true, false);
export const nId = nullable(id());
export const nText = nullable(text);
export const nFloat = nullable(float);
export const nI32 = nullable(i32);
export const nI32NonNegative = nullable(integer(0, 2_147_483_647));
export const nU32 = nullable(u32);
export const nKey = nullable(entityKey);
export const nBool = nullable(bool);
export const nVec = nullable(sparseVector(3));
export const nVec4 = nullable(sparseVector(4));

// Check bounds before the native parser allocates a tree.
export function parseJson(bytes: Uint8Array, limit = MAX_ENTRY_BYTES): unknown {
  requireValue(bytes.length <= limit, 'JSON entry too large');
  return scanJson(UTF8_DECODER.decode(bytes), bytes.length <= MAX_STRING_BYTES);
}
/** Strict parse of one JSONL row already decoded to text. `colons` is the
 * number of colons outside strings, or -1 when the row has escapes. */
export function parseJsonLine(text: string, colons: number): unknown {
  if (colons >= 0) {
    try {
      const value: unknown = JSON.parse(text);
      // The native parser keeps one of two equal keys, so a duplicate shows as
      // a missing key. A row that fails here gets its error from the scanner.
      if (countKeys(value, 1) === colons) return value;
    } catch { /* the scanner names the problem */ }
  }
  return scanJson(text, false);
}
/** Number of object keys in a parsed value without escapes, or NaN when the
 * value breaks a limit. */
function countKeys(value: unknown, depth: number): number {
  if (typeof value === 'string') return value.length * 3 <= MAX_STRING_BYTES ? 0 : NaN;
  if (typeof value === 'number') return Number.isFinite(value) ? 0 : NaN;
  if (value === null || typeof value !== 'object') return 0;
  if (depth > MAX_DEPTH) return NaN;
  if (Array.isArray(value)) {
    if (value.length > MAX_COLLECTION) return NaN;
    let keys = 0;
    for (const item of value as unknown[]) keys += countKeys(item, depth + 1);
    return keys;
  }
  const names = Object.keys(value);
  if (names.length > MAX_COLLECTION) return NaN;
  let keys = names.length;
  for (const name of names) {
    if (name.length * 3 > MAX_STRING_BYTES) return NaN;
    keys += countKeys((value as Record<string, unknown>)[name], depth + 1);
  }
  return keys;
}
// Duplicate keys, container depth, and scalar ranges are checked on the raw text.
function scanJson(s: string, small: boolean): unknown {
  const hasSurrogates = SURROGATE_RE.test(s);
  let p = 0;
  const white = () => { while (p < s.length) { const c = s.charCodeAt(p); if (c === 0x20 || c === 0x09 || c === 0x0a || c === 0x0d) p++; else break; } };
  const string = (isKey: boolean): string => {
    const start = p++;
    let hasEscape = false;
    while (p < s.length) {
      const c = s.charCodeAt(p);
      if (c === 0x5c) { hasEscape = true; p += 2; continue; }
      if (c === 0x22) { p++; if (!hasEscape) { if (!isKey && small && !hasSurrogates) return ''; const v = s.slice(start + 1, p - 1); text(v); return v; } const v = JSON.parse(s.slice(start, p)); text(v); return v; }
      p++;
    }
    throw new Error('Unterminated JSON string');
  };
  const scan = (depth: number): void => {
    white();
    const start = p, token = s[p];
    if (token === '{' || token === '[') {
      requireValue(depth <= MAX_DEPTH, 'JSON nesting limit'); p++; white();
      const end = token === '{' ? '}' : ']', keys = new Set<string>();
      let count = 0;
      if (s[p] !== end) while (true) {
        requireValue(++count <= MAX_COLLECTION, 'JSON collection limit');
        if (token === '{') {
          white(); requireValue(s[p] === '"', 'Expected JSON key'); const key = string(true);
          requireValue(!keys.has(key), 'Duplicate JSON key'); keys.add(key);
          white(); requireValue(s[p++] === ':', 'Expected colon');
        }
        scan(depth + 1); white();
        if (s[p] !== ',') break;
        p++;
      }
      requireValue(s[p++] === end, 'Invalid JSON container');
    } else if (token === '"') string(false);
    else {
      while (p < s.length) {
        const c = s.charCodeAt(p);
        if (c === 0x20 || c === 0x09 || c === 0x0a || c === 0x0d || c === 0x2c || c === 0x5d || c === 0x7d) break;
        p++;
      }
      const word = s.slice(start, p);
      requireValue(SCALAR_RE.test(word), 'Invalid JSON scalar');
      if (word !== 'true' && word !== 'false' && word !== 'null') requireValue(Number.isFinite(Number(word)), 'Nonfinite JSON number');
    }
  };
  scan(1); white(); requireValue(p === s.length, 'Trailing JSON content');
  return JSON.parse(s);
}

export function validatePath(value: unknown): asserts value is string {
  requireValue(typeof value === 'string' && value.length <= MAX_ENTRY_PATH_BYTES && /^[a-z0-9._/-]+$/.test(value) && value.split('/').every(part => part !== '' && part !== '.' && part !== '..'), 'Unsafe archive path');
}
