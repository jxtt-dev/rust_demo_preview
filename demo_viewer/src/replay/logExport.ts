// Chat/activity log export over a replay worker; stale replies are ignored.

import type { WorkerReply, WorkerRequest } from './types.ts';
import type { ReplayInput } from './source.ts';
import type { DownloadHost } from '../utils.ts';

/** Handle over one export worker. */
export interface ExportWorker {
  postMessage(request: WorkerRequest): void;
  onMessage(handler: (reply: WorkerReply) => void): void;
  onError(handler: (message: string) => void): void;
  terminate(): void;
}

/** Create the DOM worker that runs one export. */
export function createExportWorkerTransport(): ExportWorker {
  const worker = new Worker(new URL('./replay.worker.ts', import.meta.url), { type: 'module' });
  return {
    postMessage: (request) => worker.postMessage(request),
    onMessage: (handler) => {
      worker.onmessage = (event: MessageEvent<WorkerReply>) => handler(event.data);
    },
    onError: (handler) => {
      worker.onerror = (event: ErrorEvent) => handler(event.message || 'Worker error');
    },
    terminate: () => worker.terminate(),
  };
}

export interface LogExportView {
  setLogStatus(message: string): void;
  setActivityExportBusy(busy: boolean): void;
}

export interface LogExportDeps {
  view: LogExportView;
  download: DownloadHost;
  workerFactory: () => ExportWorker;
  session(): number;
  file(): ReplayInput | undefined;
  duration(): number;
}

/** Sanitized base name for a log download: the opened file name without its
 * `.rustreplay`, `.rustpack`, or `.dem` extension. Falls back to "replay". */
export function exportBase(fileName: string): string {
  const base = fileName.replace(/\.(rustreplay|rustpack|dem)$/i, '').replace(/[^a-z0-9._-]+/gi, '_');
  return base || 'replay';
}

type LogKind = 'chat' | 'activity';

export class LogExport {
  private generation = 0;
  private worker: ExportWorker | undefined;
  private readonly deps: LogExportDeps;

  constructor(deps: LogExportDeps) {
    this.deps = deps;
  }

  invalidate(): void {
    this.worker?.terminate();
    this.worker = undefined;
    this.deps.download.revoke();
    this.generation++;
    this.deps.view.setActivityExportBusy(false);
  }

  exportChat(): void {
    this.run('chat');
  }

  exportActivity(): void {
    this.run('activity');
  }

  private run(kind: LogKind): void {
    const file = this.deps.file();
    if (!file || !this.deps.duration()) {
      this.deps.view.setLogStatus('No replay is open to export.');
      return;
    }
    const activity = kind === 'activity';
    const label = activity ? 'Activity' : 'Chat';
    this.worker?.terminate();
    this.worker = undefined;
    this.deps.download.revoke();
    // Starting any export cancels an in-flight one.
    const generationId = ++this.generation, currentSession = this.deps.session();
    let worker: ExportWorker;
    try {
      worker = this.deps.workerFactory();
    } catch (error) {
      this.deps.view.setActivityExportBusy(false);
      this.deps.view.setLogStatus(`${label} export failed: ${error instanceof Error ? error.message : String(error)}`);
      return;
    }
    this.worker = worker;
    this.deps.view.setActivityExportBusy(activity);
    let text = '';
    this.deps.view.setLogStatus(`Exporting full ${kind} log…`);
    // Stale while superseded, invalidated, or a new file opened.
    const stale = (): boolean =>
      worker !== this.worker || generationId !== this.generation || currentSession !== this.deps.session();
    const retire = (): void => {
      worker.terminate();
      if (this.worker === worker) this.worker = undefined;
    };
    const fail = (message: string): void => {
      this.deps.view.setActivityExportBusy(false);
      this.deps.view.setLogStatus(`${label} export failed: ${message || 'worker error'}`);
      retire();
    };
    worker.onError(message => {
      if (stale()) return;
      fail(message);
    });
    worker.onMessage(reply => {
      if (stale()) {
        retire();
        return;
      }
      if (reply.type === 'error') {
        fail(reply.message);
        return;
      }
      if (activity) {
        if (reply.type === 'activity-log') text += reply.text;
        if (reply.type !== 'activity-log-end') return;
      } else {
        if (reply.type === 'chat-log') text += reply.text;
        if (reply.type !== 'chat-log-end') return;
      }
      retire();
      this.deps.view.setActivityExportBusy(false);
      this.deps.download.download(`${exportBase(file.name)}-${kind}.jsonl`, new Blob([text], { type: 'application/x-ndjson' }));
      this.deps.view.setLogStatus(`Exported ${text ? text.split('\n').filter(Boolean).length : 0} ${kind} records.`);
    });
    worker.postMessage({ type: activity ? 'activity-log' : 'chat-log', file, generation: generationId });
  }
}
