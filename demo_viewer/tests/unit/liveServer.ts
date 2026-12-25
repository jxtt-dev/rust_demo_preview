// A launcher for tests: it answers the live requests from rows in memory.

import type { LiveFetch } from '../../src/replay/liveArchive.ts';

/** Pack rows with the plain tags of the chunk format. */
export function packRows(rows: readonly unknown[]): Uint8Array<ArrayBuffer> {
  const strings: string[] = [], shapes: string[][] = [], out: number[] = [];
  const varint = (value: number): void => {
    for (; value >= 128; value = Math.floor(value / 128)) out.push((value % 128) | 0x80);
    out.push(value);
  };
  const index = (list: unknown[], item: unknown): number => {
    const key = JSON.stringify(item), found = list.findIndex(other => JSON.stringify(other) === key);
    return found === -1 ? list.push(item) - 1 : found;
  };
  const write = (value: unknown): void => {
    if (value === null) out.push(0);
    else if (typeof value === 'boolean') out.push(value ? 2 : 1);
    else if (typeof value === 'string') { out.push(6); varint(index(strings, value)); }
    else if (typeof value === 'number') {
      if (Number.isSafeInteger(value) && value >= 0) { out.push(3); varint(value); }
      else out.push(5, ...new Uint8Array(new Float64Array([value]).buffer));
    } else if (Array.isArray(value)) { out.push(7); varint(value.length); value.forEach(write); }
    else {
      const entries = Object.entries(value as object).filter(([, item]) => item !== undefined);
      const shape = index(shapes, entries.map(([name]) => name));
      out.push(8, shape & 0xff, shape >> 8);
      for (const [, item] of entries) write(item);
    }
  };
  rows.forEach(write);
  const text = new TextEncoder(), stringBytes = text.encode(JSON.stringify(strings)), shapeBytes = text.encode(JSON.stringify(shapes));
  const stringsAt = 16 + out.length, shapesAt = stringsAt + stringBytes.length;
  const chunk = new Uint8Array(shapesAt + shapeBytes.length);
  new Uint32Array(chunk.buffer, 0, 4).set([chunk.length, rows.length, stringsAt, shapesAt]);
  chunk.set(out, 16);
  chunk.set(stringBytes, stringsAt);
  chunk.set(shapeBytes, shapesAt);
  return chunk;
}

export const SESSION = '0123456789abcdef0123456789abcdef';

export class LiveServer {
  readonly requests: string[] = [];
  /** Replies by path after the session id, for example `events?from=0&to=0`. */
  readonly bodies = new Map<string, Uint8Array<ArrayBuffer> | string>();
  /** Reply to the open request; the default accepts it. */
  openReply: () => Response = () => Response.json({ id: SESSION });
  streamClosed = false;
  private stream: ReadableStreamDefaultController<Uint8Array> | undefined;
  private readonly queued: Uint8Array[] = [];

  /** Send update lines, now or when the viewer connects. */
  send(...updates: object[]): void {
    const bytes = new TextEncoder().encode(updates.map(update => `${JSON.stringify(update)}\n`).join(''));
    // Two pieces prove that a line may arrive in parts.
    const half = bytes.length >> 1;
    for (const piece of [bytes.slice(0, half), bytes.slice(half)]) {
      if (this.stream) this.stream.enqueue(piece);
      else this.queued.push(piece);
    }
  }

  /** End the stream as a stopped launcher does. */
  hangUp(): void { this.stream?.close(); }

  readonly fetch: LiveFetch = async (path, init) => {
    init?.signal?.throwIfAborted();
    this.requests.push(`${init?.method ?? 'GET'} ${path}`);
    if (init?.method === 'POST') return this.openReply();
    const name = path.replace(`/api/live/${SESSION}/`, '');
    if (name === 'updates?from=0') {
      return new Response(new ReadableStream<Uint8Array<ArrayBuffer>>({
        start: controller => {
          this.stream = controller;
          for (const piece of this.queued) controller.enqueue(piece as Uint8Array<ArrayBuffer>);
          init?.signal?.addEventListener('abort', () => {
            this.streamClosed = true;
            controller.error(init.signal?.reason);
          });
        },
      }));
    }
    const body = this.bodies.get(name);
    return body === undefined ? Response.json({ error: `no ${name}` }, { status: 404 }) : new Response(body);
  };
}
