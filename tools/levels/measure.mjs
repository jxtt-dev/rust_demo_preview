// Measures how much the detail levels of local models differ to the eye, for all
// models that crates/gamefiles/data/levels.txt does not cover yet, and adds them.
//
//   node tools/levels/measure.mjs <Rust folder> [part of a prefab path]
//
// Run it after a game update. It needs Cargo, the packages of demo_viewer, and
// Chrome (its path in CHROME, if it is not in the usual place). Empty levels.txt
// first to measure every model again. docs/game-files.md explains the limits.

import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = path.dirname(fileURLToPath(import.meta.url));
const ROOT = path.resolve(HERE, '../..');
const TABLE = path.join(ROOT, 'crates/gamefiles/data/levels.txt');
const CHROME = process.env.CHROME ?? 'C:/Program Files/Google/Chrome/Application/chrome.exe';
/** Factor that the reader puts on the errors of models without a line (`seen::UNMEASURED`). */
const UNMEASURED = 4;
const PAGES = 3;
const PORT = 5391;

const [install, filter = ''] = process.argv.slice(2);
if (!install) {
  console.error('usage: node tools/levels/measure.mjs <Rust folder> [part of a prefab path]');
  process.exit(2);
}
os.setPriority(os.constants.priority.PRIORITY_BELOW_NORMAL);
const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'levels-'));
const children = [];
const pause = ms => new Promise(done => setTimeout(done, ms));

function cargo(...args) {
  const run = spawnSync('cargo', args, { cwd: ROOT, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] });
  if (run.status !== 0) throw new Error(`cargo ${args[0]} failed`);
  return run.stdout;
}

async function until(attempt, what) {
  for (let i = 0; i < 300; i++) {
    const result = await attempt().catch(() => undefined);
    if (result) return result;
    await pause(200);
  }
  throw new Error(`${what} did not start`);
}

/** Serve the measuring page and the models of the game. */
async function serve() {
  const { build } = await import(pathToFileURL(path.join(ROOT, 'demo_viewer/node_modules/vite/dist/node/index.js')).href);
  await build({
    root: HERE, configFile: false, logLevel: 'warn',
    build: { outDir: path.join(folder, 'demo_viewer/dist'), target: 'esnext', emptyOutDir: true, chunkSizeWarningLimit: 5000 },
  });
  fs.mkdirSync(path.join(folder, 'demo_viewer/public'), { recursive: true });
  // The server ends with its standard input.
  const server = spawn('cargo', ['run', '--release', '-q', '-p', 'demo_parser_launcher', '--', '--serve', folder, folder, folder, String(PORT), install],
    { cwd: ROOT, stdio: ['pipe', 'ignore', 'inherit'] });
  children.push(() => server.stdin.end());
  const url = `http://127.0.0.1:${PORT}/`;
  const catalog = await until(async () => (await fetch(`${url}local/catalog.json`)).json(), 'the viewer server');
  return { url, models: catalog.models };
}

/** Open pages in a browser of its own. Each gives a function that evaluates code. */
async function openPages(url, count) {
  const browser = spawn(CHROME, [
    '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${path.join(folder, 'profile')}`, '--no-first-run',
    '--no-default-browser-check', '--disable-renderer-backgrounding', '--disable-background-timer-throttling', 'about:blank',
  ], { stdio: 'ignore' });
  children.push(() => browser.kill());
  const port = await until(async () => fs.readFileSync(path.join(folder, 'profile/DevToolsActivePort'), 'utf8').split('\n')[0], 'Chrome');
  return Promise.all(Array.from({ length: count }, async () => {
    const target = await (await fetch(`http://127.0.0.1:${port}/json/new?${url}`, { method: 'PUT' })).json();
    const socket = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((done, failed) => { socket.onopen = done; socket.onerror = failed; });
    // The answers and errors of this page.
    const waiting = new Map();
    let last = 0;
    socket.onmessage = ({ data }) => {
      const message = JSON.parse(data);
      if (message.method === 'Runtime.exceptionThrown') console.log(message.params.exceptionDetails.exception?.description);
      waiting.get(message.id)?.(message);
      waiting.delete(message.id);
    };
    const evaluate = async expression => {
      const { result, error } = await new Promise(done => {
        waiting.set(++last, done);
        socket.send(JSON.stringify({ id: last, method: 'Runtime.evaluate', params: { expression, awaitPromise: true, returnByValue: true } }));
      });
      if (error || result.exceptionDetails) throw new Error(error?.message ?? result.exceptionDetails.exception?.description ?? 'page error');
      return result.result.value;
    };
    socket.send(JSON.stringify({ id: 0, method: 'Runtime.enable' }));
    await until(() => evaluate('window.ready === true'), 'the page');
    return evaluate;
  }));
}

try {
  const rows = new Map(fs.readFileSync(TABLE, 'utf8').split('\n').filter(Boolean).map(line => {
    const [prefab, triangles, errors] = line.split('\t');
    return [prefab, { triangles, errors }];
  }));
  cargo('build', '--release', '-p', 'demo_parser_launcher');
  const { url, models } = await serve();
  const list = path.join(folder, 'prefabs.txt');
  const prefabs = models.map(name => name.replace(/\.glb$/, '.prefab'));
  fs.writeFileSync(list, prefabs.join('\n'));
  // A model with a line of its own comes without the levels that never look right.
  const kept = ({ triangles, errors }) => {
    const wanted = errors.split(',');
    return triangles.split(',').filter((_, i) => i === 0 || wanted[i - 1] !== '-').join(',');
  };
  const open = [];
  for (const line of cargo('run', '--release', '-q', '-p', 'demo_parser_gamefiles', '--example', 'measure', '--', install, list).split('\n')) {
    const [prefab, result, , , , , levels] = line.split('\t');
    if (result !== 'ok') continue;
    const triangles = levels.split(' ').map(level => level.split(':')[0]);
    const row = rows.get(prefab);
    if (triangles.length < 2 || (row && kept(row) === triangles.join(','))) continue;
    open.push({ prefab, triangles: triangles.join(',') });
  }
  const jobs = open.filter(({ prefab }) => prefab.includes(filter));
  console.log(`${models.length} models, ${open.length} without measured levels, ${jobs.length} to do`);
  const present = new Set(prefabs);
  for (const prefab of rows.keys()) if (!present.has(prefab)) rows.delete(prefab);
  let done = 0;
  const pages = jobs.length ? await openPages(url, Math.min(PAGES, jobs.length)) : [];
  await Promise.all(pages.map(async evaluate => {
    for (let job = jobs.shift(); job; job = jobs.shift()) {
      const name = job.prefab.replace(/\.prefab$/, '.glb');
      try {
        const errors = await evaluate(`fitLevels(${JSON.stringify(name)}, ${1 / UNMEASURED})`);
        rows.set(job.prefab, { triangles: job.triangles, errors: errors.map(error => error === null ? '-' : String(+error.toPrecision(4))).join(',') });
      } catch (error) {
        console.log(`${name}: ${error.message}`);
      }
      if (++done % 50 === 0) console.log(`${done} done`);
    }
  }));
  const lines = [...rows].sort(([a], [b]) => a < b ? -1 : 1).map(([prefab, { triangles, errors }]) => `${prefab}\t${triangles}\t${errors}\n`);
  fs.writeFileSync(TABLE, lines.join(''));
  console.log(`${rows.size} models in ${path.relative(ROOT, TABLE)}. Build the tool again to use them.`);
} finally {
  for (const stop of children) stop();
  await pause(1000);
  fs.rmSync(folder, { recursive: true, force: true, maxRetries: 5 });
}
