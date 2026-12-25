import assert from 'node:assert/strict';
import { test } from 'node:test';
import { LogExport, exportBase, type ExportWorker } from '../../src/replay/logExport.ts';
import type { DownloadHost } from '../../src/utils.ts';
import type { WorkerReply, WorkerRequest } from '../../src/replay/types.ts';

class FakeExportWorker implements ExportWorker {
  messages: WorkerRequest[] = [];
  terminated = false;
  private messageCb: ((reply: WorkerReply) => void) | undefined;
  private errorCb: ((message: string) => void) | undefined;
  postMessage(request: WorkerRequest): void { this.messages.push(request); }
  onMessage(handler: (reply: WorkerReply) => void): void { this.messageCb = handler; }
  onError(handler: (message: string) => void): void { this.errorCb = handler; }
  terminate(): void { this.terminated = true; }
  emit(reply: WorkerReply): void { this.messageCb?.(reply); }
  fail(message: string): void { this.errorCb?.(message); }
  generation(): number {
    const request = this.messages[0];
    return request && 'generation' in request ? request.generation : 0;
  }
}

class FakeView {
  logStatuses: string[] = [];
  activityBusy: boolean[] = [];
  setLogStatus(message: string): void { this.logStatuses.push(message); }
  setActivityExportBusy(busy: boolean): void { this.activityBusy.push(busy); }
}

class FakeDownload implements DownloadHost {
  downloads: Array<{ name: string; data: Blob }> = [];
  revokes = 0;
  download(name: string, data: Blob): void { this.downloads.push({ name, data }); }
  revoke(): void { this.revokes++; }
}

interface Env {
  log: LogExport;
  view: FakeView;
  download: FakeDownload;
  workers: FakeExportWorker[];
  session: { value: number };
  file: { value: File | undefined };
  duration: { value: number };
}

function makeEnv(): Env {
  const env: Env = {
    log: undefined as never,
    view: new FakeView(),
    download: new FakeDownload(),
    workers: [],
    session: { value: 1 },
    file: { value: undefined },
    duration: { value: 1000 },
  };
  env.log = new LogExport({
    view: env.view,
    download: env.download,
    workerFactory: () => {
      const worker = new FakeExportWorker();
      env.workers.push(worker);
      return worker;
    },
    session: () => env.session.value,
    file: () => env.file.value,
    duration: () => env.duration.value,
  });
  return env;
}

test('chat and activity exports download JSONL with sanitized names', async () => {
  const env = makeEnv();
  env.file.value = new File(['x'], 'a.rustreplay');
  env.log.exportChat();
  assert.equal(env.workers.length, 1);
  const chat = env.workers[0];
  assert.equal(chat.messages[0].type, 'chat-log');
  assert.equal(env.view.activityBusy.at(-1), false);
  assert.equal(env.view.logStatuses.at(-1), 'Exporting full chat log…');
  const chatGeneration = chat.generation();
  chat.emit({ type: 'chat-log', generation: chatGeneration, text: '{}\n'.repeat(2) });
  chat.emit({ type: 'chat-log', generation: chatGeneration, text: '{"c":3}\n' });
  chat.emit({ type: 'chat-log-end', generation: chatGeneration });
  assert.equal(env.download.downloads.length, 1);
  assert.equal(env.download.downloads[0].name, 'a-chat.jsonl');
  assert.equal(await env.download.downloads[0].data.text(), '{}\n{}\n{"c":3}\n');
  assert.equal(env.view.logStatuses.at(-1), 'Exported 3 chat records.');
  assert.equal(chat.terminated, true);

  env.file.value = new File(['x'], 'My Activity File.rustreplay');
  env.log.exportActivity();
  assert.equal(env.workers.length, 2);
  const activity = env.workers[1];
  const activityGeneration = activity.generation();
  assert.equal(env.view.activityBusy.at(-1), true);
  activity.emit({ type: 'activity-log', generation: activityGeneration, text: '{"x":1}\n' });
  activity.emit({ type: 'activity-log-end', generation: activityGeneration });
  assert.equal(env.download.downloads.length, 2);
  assert.equal(env.download.downloads[1].name, 'My_Activity_File-activity.jsonl');
  assert.equal(await env.download.downloads[1].data.text(), '{"x":1}\n');
  assert.equal(env.view.activityBusy.at(-1), false);
  assert.equal(env.view.logStatuses.at(-1), 'Exported 1 activity records.');
});

test('a stale worker error cannot change a newer export', () => {
  const env = makeEnv();
  env.file.value = new File(['x'], 'a.rustreplay');

  env.log.exportActivity();
  const firstActivity = env.workers[0];
  env.log.exportActivity();
  const secondActivity = env.workers[1];
  assert.notEqual(firstActivity, secondActivity);
  assert.equal(env.view.activityBusy.at(-1), true);
  firstActivity.fail('old worker boom');
  assert.equal(env.view.activityBusy.at(-1), true, 'stale worker error must not clear busy');
  assert.equal(env.view.logStatuses.at(-1), 'Exporting full activity log…', 'stale worker error must not overwrite status');
  const activityGeneration = secondActivity.generation();
  secondActivity.emit({ type: 'activity-log-end', generation: activityGeneration });
  assert.equal(env.view.activityBusy.at(-1), false);
  assert.equal(env.download.downloads.length, 1);

  env.log.exportChat();
  const firstChat = env.workers[2];
  env.log.exportChat();
  const secondChat = env.workers[3];
  const downloadsBefore = env.download.downloads.length;
  firstChat.fail('late crash');
  assert.equal(env.view.logStatuses.at(-1), 'Exporting full chat log…');
  assert.equal(env.download.downloads.length, downloadsBefore);
  const chatGeneration = secondChat.generation();
  secondChat.emit({ type: 'chat-log', generation: chatGeneration, text: '{}' });
  secondChat.emit({ type: 'chat-log-end', generation: chatGeneration });
  assert.equal(env.download.downloads.length, downloadsBefore + 1);
});

test('replies from a superseded session are dropped', () => {
  const env = makeEnv();
  env.file.value = new File(['x'], 'a.rustreplay');
  env.log.exportChat();
  const worker = env.workers[0];
  const generation = worker.generation();
  env.session.value = 2;
  worker.emit({ type: 'error', generation, message: 'late failure' });
  assert.equal(env.view.logStatuses.at(-1), 'Exporting full chat log…');
  worker.emit({ type: 'chat-log', generation, text: '{"late":1}\n' });
  worker.emit({ type: 'chat-log-end', generation });
  assert.equal(env.download.downloads.length, 0);
  assert.equal(worker.terminated, true);
});

test('invalidate cancels the export and drops late replies', () => {
  const env = makeEnv();
  env.file.value = new File(['x'], 'a.rustreplay');
  env.log.exportActivity();
  const worker = env.workers[0];
  const generation = worker.generation();
  env.log.invalidate();
  assert.equal(worker.terminated, true);
  assert.equal(env.view.activityBusy.at(-1), false, 'invalidate must clear the activity busy state');
  assert.ok(env.download.revokes > 0);
  const before = env.download.downloads.length;
  worker.emit({ type: 'activity-log', generation, text: '{"late":1}\n' });
  worker.emit({ type: 'activity-log-end', generation });
  assert.equal(env.download.downloads.length, before, 'stale terminal replies must not download');
  assert.equal(env.view.activityBusy.at(-1), false, 'stale replies must not re-publish busy');
});

test('repeated late end replies do not duplicate or clear state', () => {
  const env = makeEnv();
  env.file.value = new File(['x'], 'a.rustreplay');

  env.log.exportChat();
  const chat = env.workers[0];
  const chatGeneration = chat.generation();
  chat.emit({ type: 'chat-log', generation: chatGeneration, text: '{"a":1}\n' });
  chat.emit({ type: 'chat-log-end', generation: chatGeneration });
  assert.equal(env.download.downloads.length, 1);
  chat.emit({ type: 'chat-log-end', generation: chatGeneration });
  assert.equal(env.download.downloads.length, 1, 'a completed worker must not download twice');
  assert.equal(env.view.logStatuses.at(-1), 'Exported 1 chat records.');

  env.log.exportActivity();
  const firstActivity = env.workers[1];
  const firstGeneration = firstActivity.generation();
  firstActivity.emit({ type: 'activity-log-end', generation: firstGeneration });
  assert.equal(env.download.downloads.length, 2);
  assert.equal(env.view.activityBusy.at(-1), false);
  env.log.exportActivity();
  const secondActivity = env.workers[2];
  assert.equal(env.view.activityBusy.at(-1), true);
  firstActivity.emit({ type: 'activity-log-end', generation: firstGeneration });
  assert.equal(env.download.downloads.length, 2);
  assert.equal(env.view.activityBusy.at(-1), true, 'stale activity end must not clear the new export busy state');
  const currentGeneration = secondActivity.generation();
  secondActivity.emit({ type: 'activity-log', generation: currentGeneration, text: '{"ok":1}\n' });
  secondActivity.emit({ type: 'activity-log-end', generation: currentGeneration });
  assert.equal(env.download.downloads.length, 3);
  assert.equal(env.view.activityBusy.at(-1), false);
});

test('export errors surface and the next export recovers', () => {
  const env = makeEnv();
  env.file.value = new File(['x'], 'a.rustreplay');
  env.log.exportActivity();
  const first = env.workers[0];
  const generation = first.generation();
  first.emit({ type: 'error', generation, message: 'disk full' });
  assert.equal(env.view.logStatuses.at(-1), 'Activity export failed: disk full');
  assert.equal(env.view.activityBusy.at(-1), false);
  assert.equal(first.terminated, true);
  assert.equal(env.download.downloads.length, 0);

  env.log.exportActivity();
  const second = env.workers[1];
  assert.equal(env.view.activityBusy.at(-1), true);
  second.emit({ type: 'activity-log', generation: second.generation(), text: '{"r":1}\n' });
  second.emit({ type: 'activity-log-end', generation: second.generation() });
  assert.equal(env.download.downloads.length, 1);
  assert.equal(env.view.logStatuses.at(-1), 'Exported 1 activity records.');

  env.log.exportChat();
  const chat = env.workers[2];
  chat.fail('Worker terminated');
  assert.equal(env.view.logStatuses.at(-1), 'Chat export failed: Worker terminated');
  assert.equal(chat.terminated, true);
});

test('exportBase removes only the replay or demo extension and keeps a fallback', () => {
  assert.equal(exportBase('my Replay File.rustreplay'), 'my_Replay_File');
  assert.equal(exportBase('name.dem'), 'name');
  assert.equal(exportBase('name.zip'), 'name.zip');
  assert.equal(exportBase(''), 'replay');
});

test('an export without an open replay reports it and starts no worker', () => {
  const env = makeEnv();
  env.log.exportChat();
  assert.equal(env.workers.length, 0);
  assert.equal(env.view.logStatuses.at(-1), 'No replay is open to export.');
});

test('a worker factory failure clears the activity spinner and reports the error', () => {
  const env = makeEnv();
  env.file.value = new File(['x'], 'a.rustreplay');
  const log = new LogExport({
    view: env.view,
    download: env.download,
    workerFactory: () => { throw new Error('worker blocked'); },
    session: () => env.session.value,
    file: () => env.file.value,
    duration: () => env.duration.value,
  });
  log.exportActivity();
  assert.equal(env.view.activityBusy.at(-1), false);
  assert.equal(env.view.logStatuses.at(-1), 'Activity export failed: worker blocked');
  assert.equal(env.download.downloads.length, 0);
});
