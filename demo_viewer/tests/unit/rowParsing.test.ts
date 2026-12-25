import assert from 'node:assert/strict';
import { test } from 'node:test';
import { countColons, KnownRows, ReplayArchive } from '../../src/replay/archive.ts';
import { parseJson, parseJsonLine } from '../../src/replay/checks.ts';
import { MAX_DEPTH, MAX_STRING_BYTES } from '../../src/replay/limits.ts';
import type { EntryIndex, Manifest } from '../../src/replay/types.ts';
import { archiveBlob } from './conformance.ts';

const PATH = 'aux/players.json';

/** Rows of one archive entry that holds `lines`. */
async function read(lines: string[], check?: (value: unknown) => void, rows?: KnownRows<unknown>): Promise<unknown[]> {
  const bytes = new TextEncoder().encode(lines.map(line => `${line}\n`).join(''));
  let index: EntryIndex | undefined;
  const archive = await ReplayArchive.open(await archiveBlob((entries: Map<string, Uint8Array>, manifest: Manifest) => {
    entries.set(PATH, bytes);
    Object.assign(manifest.aux.players, { bytes: bytes.length });
    index = { ...manifest.aux.players, records: lines.length };
  }));
  try {
    return await archive.lines(index!, undefined, check, rows);
  } finally {
    await archive.close();
  }
}

const outcome = async (run: () => unknown): Promise<unknown> => {
  try {
    return { value: await run() };
  } catch (error) {
    return { error: (error as Error).message.replace(/^[^ ]+:0: /, '') };
  }
};

// The fast parse of a row must accept and reject exactly what the scanner does.
test('a row gives the value or the error of the strict scanner', async () => {
  const nested = (depth: number): string => '['.repeat(depth) + '0' + ']'.repeat(depth);
  const rows = [
    '{"a":1,"b":{"c":[1,2,{"d":null}]},"e":"x:y"}',
    '{"x":0,"x":1}', '{"a":{"x":0,"x":1}}', '{"a":[{"b":1,"b":1}]}',
    '{"a":":","a":1}', '{"a:b":1}', '{":":":"}', '{"a":"\\"","a":":"}', '{"\\u0061":1,"a":2}', '{"a":"\\u003a"}',
    '{"x":1e999}', '{"x":-1e999}', '{"x":"\\ud800"}', '{"x":"世界:"}', '{"unknown":undefined}', '{"x":1,}', '{"x":1} x', '{"x":', '01', '"',
    ' {"a" : 1 , "b":\t2} ', '{"__proto__":{"a":1}}', '{"constructor":1,"constructor":2}', '-0', 'true', '"a:b"',
    nested(MAX_DEPTH), nested(MAX_DEPTH + 1),
    JSON.stringify('a'.repeat(MAX_STRING_BYTES)), JSON.stringify('a'.repeat(MAX_STRING_BYTES + 1)), JSON.stringify({ ['k'.repeat(MAX_STRING_BYTES + 1)]: 1 }),
    JSON.stringify('é'.repeat(MAX_STRING_BYTES / 2)), JSON.stringify('é'.repeat(MAX_STRING_BYTES / 2 + 1)),
  ];
  for (const row of rows) {
    const expected = await outcome(() => [parseJson(new TextEncoder().encode(row))]);
    assert.deepEqual(await outcome(() => read([row])), expected, row.slice(0, 60));
  }
});

test('a known row is the same object and is not checked again', async () => {
  const rows = new KnownRows<unknown>(), checked: unknown[] = [];
  const first = await read(['{"a":1}', '{"b":2}'], value => checked.push(value), rows);
  const second = await read(['{"b":2}', '{"c":3}', '{"a":1}'], value => checked.push(value), rows);
  assert.deepEqual(second, [{ b: 2 }, { c: 3 }, { a: 1 }]);
  assert.equal(second[0], first[1]);
  assert.equal(second[2], first[0]);
  assert.equal(checked.length, 3);
  await assert.rejects(read(['{"d":4}'], () => { throw new Error('bad row'); }, rows), /players\.json:0: bad row/);
  assert.equal(rows.get('{"d":4}'), undefined, 'a rejected row is not kept');
});

test('known rows stay inside their text limit', () => {
  const rows = new KnownRows<number>(100);
  for (let i = 0; i < 1000; i++) {
    rows.set(String(i).padStart(10, '0'), i);
    assert.ok(rows.size <= 20);
    assert.equal(rows.get('0000000000'), 0, 'a row in use survives');
  }
  rows.clear();
  assert.equal(rows.size, 0);
});

/** Random JSON text: mostly valid, with repeated keys, escaped keys, large
 * numbers, and single damaged characters. */
function randomRow(random: () => number): string {
  const pick = <T>(items: readonly T[]): T => items[Math.floor(random() * items.length)];
  const key = (): string => pick(['"a"', '"b"', '"\\u0061"', '"a:b"', '"__proto__"', '"constructor"', '"0"', '"1"', '"é"', '""', '"\\""', '"toString"']);
  const space = (): string => random() < 0.1 ? pick([' ', '\t', '\r', '  ']) : '';
  const value = (depth: number): string => {
    const kind = random();
    if (depth < 5 && kind < 0.35) return `{${Array.from({ length: Math.floor(random() * 4) }, () => `${space()}${key()}${space()}:${value(depth + 1)}`).join(',')}${space()}}`;
    if (depth < 5 && kind < 0.55) return `[${Array.from({ length: Math.floor(random() * 4) }, () => value(depth + 1)).join(',')}]`;
    return space() + pick(['0', '-0', '1', '-1.5', '1e3', '1e308', '1e309', '-1e999', '123456789012345678901234567890', '0.1e-400', 'true', 'false', 'null', '":"', '"a:b"', '"\\\\"', '"\\ud800"', '"\\ud83d\\ude00"', '"世界"', '""']) + space();
  };
  const row = value(0);
  if (random() < 0.7) return row;
  const at = Math.floor(random() * (row.length + 1));
  return row.slice(0, at) + pick(['', '"', ':', ',', '{', '}', '[', ']', '\\', '0', '.', 'e', '-', 'x', ' ']) + row.slice(at + Math.floor(random() * 2));
}

test('random rows give the value or the error of the strict scanner', async () => {
  // A fixed seed, so a failure repeats.
  let seed = 20_261_225;
  const random = (): number => {
    seed = (Math.imul(seed, 1_103_515_245) + 12_345) >>> 0;
    return ((seed >>> 8) & 0xffffff) / 0x1000000;
  };
  let good = 0, duplicate = 0;
  const valid: string[] = [], expected: unknown[] = [];
  for (let i = 0; i < 40_000; i++) {
    const row = randomRow(random);
    if (row === '') continue;
    const bytes = new TextEncoder().encode(row);
    const strict = await outcome(() => parseJson(bytes)), fast = await outcome(() => parseJsonLine(row, countColons(bytes, 0, bytes.length)));
    assert.deepEqual(fast, strict, row);
    if ('value' in (strict as object)) {
      good++;
      valid.push(row);
      expected.push((strict as { value: unknown }).value);
    } else if ((strict as { error: string }).error === 'Duplicate JSON key') duplicate++;
  }
  assert.ok(good > 5000 && duplicate > 1000, `${good} good rows, ${duplicate} with a duplicate key`);
  // The archive splits an entry into rows and counts each one by itself.
  assert.deepEqual(await read(valid), expected);
});
