"use strict";

/* Launcher frontend: tab state, sortable table, on-demand poll loop. */

const POLL_FAST_MS = 150;
const POLL_IDLE_MS = 250;
const MAX_LOG_CHARS = 200000;
/* Folder fields; the names are also the kinds of the browse dialog. */
const FOLDERS = ["rust", "demo", "output", "maps"];

const state = {
  tab: "export",
  demos: [],
  packs: [],
  tasks: [],
  sortKey: "name",
  sortDir: 1,
  selected: new Set(),
  extractKind: "chat",
  contents: "full",
  trimStart: "",
  trimEnd: "",
  trimStyle: "synthetic",
  busy: false,
  viewerRunning: false,
  fetchActive: false,
  assetsChecking: false,
  assetsOk: null,
  localModels: false,
  mapsChecking: false,
  mapStatus: {},
  activeLog: null,
  maxDemos: 0,
  viewerPending: false,
};

const pending = new Map();
let nextId = 1;

function call(method, args = null) {
  return new Promise((resolve) => {
    const id = nextId++;
    pending.set(id, resolve);
    window.ipc.postMessage(JSON.stringify({ id, method, args }));
  });
}

window.__launcherResolve = (id, result) => {
  const resolve = pending.get(id);
  if (!resolve) {
    /* An unreadable request has no pending id; still show its error. */
    if (result && result.ok === false && result.error) showError(result.error);
    return;
  }
  pending.delete(id);
  resolve(result);
};

/* The Rust side asks here only when it would close during a run. */
window.__launcherCloseRequested = () => {
  if (!window.confirm("A job is still running. Stop it and close the launcher?")) return;
  bridge.close_window();
};

const bridge = {
  get_initial_state: () => call("get_initial_state"),
  browse_folder: (kind, currentPath) => call("browse_folder", { kind, current_path: currentPath }),
  set_folders: (rustDir, demoDir, outputDir, mapsDir) => call("set_folders", { rust_dir: rustDir, demo_dir: demoDir, output_dir: outputDir, maps_dir: mapsDir }),
  set_keep_maps: (keep) => call("set_keep_maps", { keep }),
  list_files: () => call("list_files"),
  start_export: (demoNames, contents) => call("start_export", { demo_names: demoNames, contents }),
  restore_pack: (name) => call("restore_pack", { name }),
  start_extract: (demoNames, extractKind) => call("start_extract", { demo_names: demoNames, extract_kind: extractKind }),
  start_trim: (demoName, startSec, endSec, style) => call("start_trim", { demo_name: demoName, start_sec: startSec, end_sec: endSec, style }),
  stop_run: () => call("stop_run"),
  close_window: () => call("close_window"),
  poll_state: () => call("poll_state"),
  get_task_log: (demoName) => call("get_task_log", { demo_name: demoName }),
  fetch_assets: () => call("fetch_assets"),
  toggle_viewer: (portStr) => call("toggle_viewer", { port_str: portStr }),
  open_browser: () => call("open_browser"),
  watch_demo: (demoName, portStr) => call("watch_demo", { demo_name: demoName, port_str: portStr }),
};

const $ = (id) => document.getElementById(id);

function showError(message) {
  const banner = $("error-banner");
  banner.textContent = String(message);
  banner.hidden = false;
}

function clearError() {
  $("error-banner").hidden = true;
}

/* Show the backend error text and report false when the reply failed. */
function ok(reply) {
  if (reply && reply.ok === true) {
    clearError();
    return true;
  }
  if (reply && reply.cancelled) return false;
  showError(reply && reply.error ? reply.error : "The launcher did not answer.");
  return false;
}

function maxSelected() {
  if (state.tab === "export") return Infinity;
  return state.tab === "trim" ? 1 : state.maxDemos;
}

function fmtDate(mtime) {
  if (mtime == null) return "--";
  const d = new Date(mtime * 1000);
  const p = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

function fmtSize(bytes) {
  return `${(bytes / 1048576).toFixed(2)} MiB`;
}

function sortedDemos() {
  return [...state.demos].sort((a, b) => {
    const key = state.sortKey;
    const av = a[key];
    const bv = b[key];
    if (typeof av === "string") return av.localeCompare(bv) * state.sortDir;
    if (av == null) return 1;
    if (bv == null) return -1;
    return (av - bv) * state.sortDir;
  });
}

/* Fill the map cell of one demo row from the last known status. */
function fillMapCell(cell, name) {
  const map = state.mapStatus[name];
  cell.className = "col-map" + (map ? ` map-${map.state}` : "");
  cell.textContent = map ? map.text : state.mapsChecking ? "Checking..." : "--";
  cell.title = map ? map.detail : "";
}

function renderMapCells() {
  for (const cell of document.querySelectorAll("#demo-tbody td[data-map-of]")) {
    fillMapCell(cell, cell.dataset.mapOf);
  }
}

function focusedDemoName(tbody) {
  const active = document.activeElement;
  if (!active || !tbody.contains(active) || !active.dataset) return null;
  return active.dataset.demoName || null;
}

function renderTable() {
  const tbody = $("demo-tbody");
  const focusedName = focusedDemoName(tbody);
  tbody.innerHTML = "";
  const max = maxSelected();
  const atLimit = state.selected.size >= max;
  for (const d of sortedDemos()) {
    const tr = document.createElement("tr");
    const isChecked = state.selected.has(d.name);
    /* The trim tab replaces the single selection, so its other rows stay enabled. */
    const disabledRow = state.busy || (max > 1 && !isChecked && atLimit);
    if (isChecked) tr.classList.add("selected");
    if (disabledRow) tr.classList.add("disabled");
    const tdC = document.createElement("td");
    const cb = document.createElement("input");
    cb.type = "checkbox";
    cb.checked = isChecked;
    cb.disabled = disabledRow;
    cb.dataset.demoName = d.name;
    cb.setAttribute("aria-label", `Select ${d.name}`);
    cb.addEventListener("click", (e) => e.stopPropagation());
    cb.addEventListener("change", () => toggleSelect(d.name, cb.checked));
    tdC.appendChild(cb);
    const tdN = document.createElement("td");
    tdN.textContent = d.name;
    tdN.title = d.name;
    const tdD = document.createElement("td");
    tdD.className = "col-date";
    tdD.textContent = fmtDate(d.mtime);
    const tdS = document.createElement("td");
    tdS.className = "col-size";
    tdS.textContent = fmtSize(d.size_bytes);
    const tdW = document.createElement("td");
    const watch = document.createElement("button");
    watch.className = "btn btn-sm";
    watch.textContent = "Watch";
    watch.disabled = !canUseViewer();
    watch.dataset.watch = "";
    watch.setAttribute("aria-label", `Watch ${d.name} in the browser`);
    watch.addEventListener("click", (e) => {
      e.stopPropagation();
      watchDemo(d.name);
    });
    tdW.appendChild(watch);
    const tdM = document.createElement("td");
    tdM.dataset.mapOf = d.name;
    fillMapCell(tdM, d.name);
    tr.append(tdC, tdN, tdD, tdS, tdM, tdW);
    if (!disabledRow) {
      tr.addEventListener("click", () => toggleSelect(d.name, !state.selected.has(d.name)));
    }
    tbody.appendChild(tr);
  }
  if (focusedName) {
    const next = [...tbody.querySelectorAll("input[data-demo-name]")]
      .find((cb) => cb.dataset.demoName === focusedName);
    if (next) next.focus();
  }
  $("demo-table-summary").textContent = `DEMO FILES (${state.selected.size}${max === Infinity ? "" : `/${max}`} selected)`;
  document.querySelectorAll("#demo-table thead th[data-sort]").forEach((th) => {
    const base = th.textContent.replace(/ [▲▼]$/, "");
    const active = th.dataset.sort === state.sortKey;
    th.textContent = active ? `${base} ${state.sortDir === 1 ? "▲" : "▼"}` : base;
    th.setAttribute("aria-sort", active ? (state.sortDir === 1 ? "ascending" : "descending") : "none");
  });
  const all = state.demos.length > 0 && state.demos.every((d) => state.selected.has(d.name));
  $("select-all").checked = all;
  $("select-all").disabled = state.busy;
  updateButtons();
}

/* Converted files of the output folder. */
function renderPacks() {
  const tbody = $("pack-tbody");
  tbody.innerHTML = "";
  const button = (text, name, action) => {
    const td = document.createElement("td");
    const b = document.createElement("button");
    b.className = "btn btn-sm";
    b.textContent = text;
    b.setAttribute("aria-label", `${text} ${name}`);
    b.addEventListener("click", action);
    td.appendChild(b);
    return [td, b];
  };
  for (const p of state.packs) {
    const cell = (text, className = "") => {
      const td = document.createElement("td");
      td.textContent = text;
      td.title = p.problem || text;
      td.className = className;
      return td;
    };
    const tr = document.createElement("tr");
    const larger = p.demo_bytes != null && p.size_bytes > p.demo_bytes;
    const original = p.problem ? "Cannot be read" : p.demo_bytes == null ? "Not included" : fmtSize(p.demo_bytes);
    const originalCell = cell(original, p.problem ? "col-size map-error" : "col-size");
    const sizeCell = cell(fmtSize(p.size_bytes), "col-size");
    if (larger) sizeCell.title = "Larger than the demo: the terrain of the replay takes more than a short demo saves.";
    tr.append(cell(p.name), sizeCell, originalCell);
    const [watchCell, watch] = button("Watch", p.name, () => watchDemo(p.name));
    watch.dataset.watch = "";
    const [restoreCell, restore] = button("Restore", p.name, async () => {
      if (ok(await bridge.restore_pack(p.name))) runPoll();
    });
    restore.dataset.restore = "";
    restore.title = `Writes ${p.demo_name || "the original demo"} into the demo folder. An existing file is never replaced.`;
    if (p.problem) watchCell.innerHTML = "";
    if (p.demo_bytes == null) restoreCell.innerHTML = "";
    tr.append(watchCell, restoreCell);
    tbody.appendChild(tr);
  }
  const packBytes = state.packs.reduce((sum, p) => sum + p.size_bytes, 0);
  const demoBytes = state.demos.reduce((sum, d) => sum + d.size_bytes, 0);
  $("pack-summary").textContent = `CONVERTED FILES (${state.packs.length}, ${fmtSize(packBytes)}; demo folder ${fmtSize(demoBytes)})`;
  updateButtons();
}

/* Total of the conversion, weighted by the size of each demo. */
function renderConvertSummary(summary) {
  const line = $("convert-summary");
  line.hidden = !summary;
  if (!summary) return;
  const sizes = new Map(state.demos.map((d) => [d.name, d.size_bytes]));
  let all = 0;
  let ready = 0;
  for (const t of state.tasks) {
    const size = sizes.get(t.name) || 1;
    all += size;
    ready += size * (t.state === "running" ? t.fraction || 0 : 1);
  }
  const parts = [`Total ${Math.floor((ready / all) * 100)} %`, `${summary.done} of ${summary.total} files`];
  if (summary.failed) parts.push(`${summary.failed} failed`);
  if (summary.demo_bytes) {
    const saved = summary.demo_bytes - summary.pack_bytes;
    parts.push(`${fmtSize(summary.demo_bytes)} of demos take ${fmtSize(summary.pack_bytes)} converted, ${fmtSize(Math.abs(saved))} ${saved < 0 ? "more" : "less"}`);
  }
  line.textContent = `${parts.join(" - ")}.`;
}

/* A run may have written demos or converted files. */
async function reloadFiles() {
  const reply = await bridge.list_files();
  if (!reply || reply.ok !== true) return;
  state.demos = reply.demos || [];
  state.packs = reply.packs || [];
  renderTable();
  renderPacks();
}

/* The viewer runs, or it can start now. */
function canUseViewer() {
  if (state.viewerPending) return false;
  return state.viewerRunning || (!state.fetchActive && (state.localModels || (!state.assetsChecking && state.assetsOk === true)));
}

/* Play one demo without an export; this also starts the viewer. */
async function watchDemo(name) {
  if (!canUseViewer()) return;
  state.viewerPending = true;
  updateButtons();
  try {
    if (ok(await bridge.watch_demo(name, $("port-input").value))) runPoll();
  } finally {
    state.viewerPending = false;
    updateButtons();
  }
}

function toggleSelect(name, on) {
  if (state.tab === "trim") {
    state.selected.clear();
    if (on) state.selected.add(name);
  } else if (on) {
    if (state.selected.size >= maxSelected()) return;
    state.selected.add(name);
  } else {
    state.selected.delete(name);
  }
  renderTable();
}

function tabDescriptions() {
  const n = state.maxDemos;
  return {
    export: `Watch plays a demo in the browser at once. Converting is optional: it stores demos as smaller .rustpack files that open faster. Demo files are never changed or deleted.`,
    extract: `Select demo files below to extract their chat logs or player lists as JSON files. Up to ${n} files can be processed in one batch.`,
    trim: "Select a single demo file below to trim it to a shorter time range. Set optional start and end timestamps in seconds.",
  };
}

function switchTab(tab) {
  if (tab !== state.tab) state.selected.clear();
  state.tab = tab;
  document.querySelectorAll(".btn-tab").forEach((b) => {
    const active = b.dataset.tab === tab;
    b.classList.toggle("active", active);
    b.setAttribute("aria-selected", active ? "true" : "false");
    b.tabIndex = active ? 0 : -1;
  });
  document.querySelectorAll("[data-panel]").forEach((p) => { p.hidden = p.dataset.panel !== tab; });
  $("tab-options-panel").hidden = tab === "export";
  const descs = tabDescriptions();
  $("tab-desc").textContent = descs[tab] || descs.export;
  renderTable();
}

function updateButtons() {
  const n = state.selected.size;
  const selectable = n >= 1 && n <= maxSelected();
  $("export-btn").disabled = state.busy || !selectable;
  $("export-all-btn").disabled = state.busy || !state.demos.length;
  document.querySelectorAll("button[data-restore]").forEach((b) => { b.disabled = state.busy; });
  $("extract-btn").disabled = state.busy || !selectable;
  $("trim-btn").disabled = state.busy || n !== 1;
  const canUse = canUseViewer();
  $("viewer-btn").disabled = !canUse;
  document.querySelectorAll("button[data-watch]").forEach((b) => { b.disabled = !canUse; });
  $("stop-btn").hidden = !state.busy;
  document.querySelectorAll(".btn-tab").forEach((b) => { b.disabled = state.busy; });
  document.querySelectorAll('#trim-style-group input, input[name="extract-kind"], input[name="contents"]').forEach((r) => { r.disabled = state.busy; });
  for (const kind of FOLDERS) {
    $(`${kind}-browse`).disabled = state.busy;
    $(`${kind}-dir`).disabled = state.busy;
  }
}

/* Accessible name of one progress row, which is also the log button. */
function progressLabel(t) {
  return `Show logs for ${t.name}: ${t.status_text}, ${t.elapsed_text || "--:--"}.`;
}

function progressPercent(t) {
  return Math.round((t.fraction || 0) * 100);
}

function buildProgressRow(t) {
  const li = document.createElement("li");
  li.className = "prog-row" + (state.activeLog === t.name ? " active" : "");
  li.dataset.name = t.name;
  li.setAttribute("role", "button");
  li.tabIndex = 0;
  li.setAttribute("aria-label", progressLabel(t));
  const top = document.createElement("div");
  top.className = "prog-top";
  const nm = document.createElement("span");
  nm.textContent = t.name;
  const meta = document.createElement("span");
  meta.className = "prog-meta";
  meta.textContent = `${t.elapsed_text || "--:--"} ${t.status_text}`;
  if (t.state === "done") meta.classList.add("status-done");
  else if (t.state === "failed") meta.classList.add("status-failed");
  else meta.classList.add("status-wait");
  top.append(nm, meta);
  const track = document.createElement("div");
  track.className = "prog-track";
  track.setAttribute("role", "progressbar");
  track.setAttribute("aria-label", `Progress for ${t.name}`);
  track.setAttribute("aria-valuemin", "0");
  track.setAttribute("aria-valuemax", "100");
  track.setAttribute("aria-valuenow", String(progressPercent(t)));
  const fill = document.createElement("div");
  fill.className = "prog-fill";
  fill.style.width = `${progressPercent(t)}%`;
  if (t.state === "done") fill.classList.add("done");
  track.appendChild(fill);
  li.append(top, track);
  return li;
}

function updateProgressRow(li, t) {
  li.className = "prog-row" + (state.activeLog === t.name ? " active" : "");
  li.dataset.name = t.name;
  li.setAttribute("aria-label", progressLabel(t));
  const nm = li.querySelector(".prog-top span:first-child");
  if (nm) nm.textContent = t.name;
  const meta = li.querySelector(".prog-meta");
  if (meta) {
    meta.textContent = `${t.elapsed_text || "--:--"} ${t.status_text}`;
    meta.className = "prog-meta" + (t.state === "done" ? " status-done" : t.state === "failed" ? " status-failed" : " status-wait");
  }
  const track = li.querySelector(".prog-track");
  if (track) track.setAttribute("aria-valuenow", String(progressPercent(t)));
  const fill = li.querySelector(".prog-fill");
  if (fill) {
    fill.style.width = `${progressPercent(t)}%`;
    fill.classList.toggle("done", t.state === "done");
  }
}

function renderProgress(tasks) {
  const list = $("progress-list");
  const sameOrder = list.children.length === tasks.length &&
    tasks.every((t, i) => list.children[i].dataset.name === t.name);
  if (sameOrder) {
    tasks.forEach((t, i) => updateProgressRow(list.children[i], t));
    return;
  }
  list.innerHTML = "";
  for (const t of tasks) list.appendChild(buildProgressRow(t));
}

function appendText(pre, text) {
  pre.textContent += (pre.textContent ? "\n" : "") + text;
  if (pre.textContent.length > MAX_LOG_CHARS) {
    pre.textContent = pre.textContent.slice(-MAX_LOG_CHARS);
  }
  pre.scrollTop = pre.scrollHeight;
}

async function openLog(name) {
  state.activeLog = name;
  renderProgress(state.tasks);
  const reply = await bridge.get_task_log(name);
  /* A newer log request won the race. */
  if (state.activeLog !== name) return;
  if (!ok(reply)) return;
  $("log-panel").hidden = false;
  $("log-title").textContent = name;
  const pre = $("task-log");
  pre.textContent = reply.lines.join("\n");
  pre.scrollTop = pre.scrollHeight;
}

function appendTaskLines(taskLogsNew) {
  if (!taskLogsNew || !state.activeLog) return;
  const lines = taskLogsNew[state.activeLog];
  if (!lines || !lines.length) return;
  appendText($("task-log"), lines.join("\n"));
}

/* Apply one backend state payload to the page. */
function applyState(s) {
  const wasBusy = state.busy;
  state.busy = !!s.busy;
  state.tasks = s.tasks || [];
  renderProgress(state.tasks);
  appendTaskLines(s.task_logs_new);
  renderConvertSummary(s.convert_summary);
  const a = s.assets || {};
  state.fetchActive = !!a.fetch_active;
  state.assetsChecking = a.checking === true;
  state.localModels = a.local === true;
  state.assetsOk = a.ok === true ? true : a.ok === false ? false : null;
  const assetsEl = $("assets-status");
  assetsEl.textContent = a.status_text || "";
  assetsEl.className = "status" + (a.ok === true || a.local ? " ok" : a.ok === false ? " err" : "");
  const assetsPercent = Math.round((a.fetch_progress || 0) * 100);
  $("assets-fill").style.width = `${assetsPercent}%`;
  $("assets-progress").setAttribute("aria-valuenow", String(assetsPercent));
  $("assets-progress").hidden = !a.fetch_active;
  const v = s.viewer || {};
  state.viewerRunning = !!v.running;
  $("fetch-btn").disabled = !!a.fetch_active || a.checking === true || state.viewerRunning;
  const viewerEl = $("viewer-status");
  viewerEl.textContent = v.status_text || "";
  viewerEl.className = "status" + (v.failed ? " err" : v.running ? " ok" : "");
  $("viewer-btn").textContent = v.running ? "Stop Viewer" : "Start Viewer";
  $("browser-btn").disabled = !v.running;
  $("port-input").disabled = !!v.running;
  const lines = s.viewer_logs_new || [];
  if (lines.length) appendText($("viewer-log"), lines.join("\n"));
  const mapStatusNew = s.map_status_new || {};
  const mapsChanged = state.mapsChecking !== !!s.maps_checking || Object.keys(mapStatusNew).length > 0;
  state.mapsChecking = !!s.maps_checking;
  Object.assign(state.mapStatus, mapStatusNew);
  if (mapsChanged) renderMapCells();
  if (s.kept_maps) renderKeptMaps(s.kept_maps);
  /* The table row and select-all disabled state follow the busy flag. */
  if (wasBusy && !state.busy) reloadFiles();
  if (state.busy !== wasBusy) renderTable();
  else updateButtons();
}

async function poll() {
  try {
    applyState(await bridge.poll_state());
  } catch {
    /* backend not ready yet */
  }
}

let pollTimer = null;
let pollInFlight = false;

function isActive() {
  return state.busy || state.fetchActive || state.assetsChecking || state.mapsChecking || state.viewerRunning;
}

function schedulePoll() {
  if (pollTimer !== null || document.hidden || !isActive()) return;
  const delay = state.busy || state.fetchActive || state.assetsChecking || state.mapsChecking ? POLL_FAST_MS : POLL_IDLE_MS;
  pollTimer = setTimeout(runPoll, delay);
}

function pausePoll() {
  if (pollTimer === null) return;
  clearTimeout(pollTimer);
  pollTimer = null;
}

async function runPoll() {
  if (pollInFlight) return;
  pollInFlight = true;
  pausePoll();
  try {
    await poll();
  } finally {
    pollInFlight = false;
  }
  schedulePoll();
}

/* Folder and size of the kept maps. */
function renderKeptMaps(kept) {
  $("keep-maps").checked = kept.keep;
  const size = `${kept.count} map${kept.count === 1 ? "" : "s"}, ${Math.round(kept.bytes / 1e6)} MB`;
  const info = `${kept.folder} (${size}; about 60 MB per map)${kept.note ? `. ${kept.note}` : ""}`;
  if ($("keep-maps-info").textContent !== info) $("keep-maps-info").textContent = info;
}

/* The backend checks the maps again after each folder change. */
function restartMapStatus() {
  state.mapStatus = {};
  state.mapsChecking = true;
}

/* Fields, the folder that stands in for an empty one, and what the client holds. */
function showFolders(folders) {
  for (const kind of FOLDERS) $(`${kind}-dir`).value = folders[`${kind}_dir`] || "";
  $("demo-dir").placeholder = folders.demo_hint || "";
  $("maps-dir").placeholder = folders.maps_hint || "Optional; Rust installs are searched automatically";
  const status = $("rust-status");
  status.textContent = folders.rust_status || "";
  status.classList.toggle("ok", folders.rust_found === true);
  status.classList.toggle("err", folders.rust_found === false);
}

/* Show the folders and demos that the backend answered with. */
function applyFolders(reply) {
  if (!ok(reply)) return;
  restartMapStatus();
  showFolders(reply.folders);
  state.demos = reply.demos || [];
  state.packs = reply.packs || [];
  renderPacks();
  const names = new Set(state.demos.map((demo) => demo.name));
  state.selected = new Set([...state.selected].filter((name) => names.has(name)));
  renderTable();
  runPoll();
}

async function syncFolders() {
  applyFolders(await bridge.set_folders(...FOLDERS.map((kind) => $(`${kind}-dir`).value)));
}

function bindTabs() {
  const tabs = [...document.querySelectorAll(".btn-tab")];
  tabs.forEach((b) => b.addEventListener("click", () => switchTab(b.dataset.tab)));
  document.querySelector(".tab-bar").addEventListener("keydown", (e) => {
    const index = tabs.findIndex((b) => b.dataset.tab === state.tab);
    let next = null;
    if (e.key === "ArrowRight") next = (index + 1) % tabs.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = tabs.length - 1;
    if (next === null) return;
    e.preventDefault();
    switchTab(tabs[next].dataset.tab);
    tabs[next].focus();
  });
}

function bindTable() {
  const sortBy = (th) => {
    const key = th.dataset.sort;
    if (state.sortKey === key) state.sortDir *= -1;
    else {
      state.sortKey = key;
      state.sortDir = 1;
    }
    renderTable();
  };
  document.querySelectorAll("#demo-table thead th[data-sort]").forEach((th) => {
    th.addEventListener("click", () => sortBy(th));
    th.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" && e.key !== " ") return;
      e.preventDefault();
      sortBy(th);
    });
  });
  $("progress-list").addEventListener("click", (e) => {
    const li = e.target.closest("li[data-name]");
    if (li) openLog(li.dataset.name);
  });
  $("progress-list").addEventListener("keydown", (e) => {
    if (e.key !== "Enter" && e.key !== " ") return;
    const li = e.target.closest("li[data-name]");
    if (!li) return;
    e.preventDefault();
    openLog(li.dataset.name);
  });
  $("select-all").addEventListener("change", (event) => {
    state.selected.clear();
    if (event.target.checked) {
      for (const demo of sortedDemos().slice(0, maxSelected())) state.selected.add(demo.name);
    }
    renderTable();
  });
}

function bindFolders() {
  $("refresh-btn").addEventListener("click", syncFolders);
  $("keep-maps").addEventListener("change", async (e) => {
    ok(await bridge.set_keep_maps(e.target.checked));
    runPoll();
  });
  for (const kind of FOLDERS) {
    const field = $(`${kind}-dir`);
    $(`${kind}-browse`).addEventListener("click", async () => applyFolders(await bridge.browse_folder(kind, field.value)));
    field.addEventListener("change", syncFolders);
    field.addEventListener("keydown", (e) => { if (e.key === "Enter") syncFolders(); });
  }
}

function bindTrim() {
  document.querySelectorAll('input[name="extract-kind"]').forEach((r) => r.addEventListener("change", () => { state.extractKind = r.value; }));
  document.querySelectorAll('input[name="contents"]').forEach((r) => r.addEventListener("change", () => { state.contents = r.value; }));
  document.querySelectorAll('input[name="trim-style"]').forEach((r) => r.addEventListener("change", () => { state.trimStyle = r.value; }));
  /* A number field reports text such as "1-30" as empty, which would mean no limit. */
  const timestamp = (input) => (input.validity.badInput ? "not a number" : input.value);
  $("trim-start").addEventListener("input", (e) => { state.trimStart = timestamp(e.target); });
  $("trim-end").addEventListener("input", (e) => { state.trimEnd = timestamp(e.target); });
}

function bindActions() {
  for (const [id, start] of [
    ["export-btn", () => bridge.start_export([...state.selected], state.contents)],
    ["export-all-btn", () => bridge.start_export(sortedDemos().map((demo) => demo.name), state.contents)],
    ["extract-btn", () => bridge.start_extract([...state.selected], state.extractKind)],
    ["trim-btn", () => {
      const [name] = [...state.selected];
      return bridge.start_trim(name, state.trimStart || null, state.trimEnd || null, state.trimStyle);
    }],
  ]) {
    $(id).addEventListener("click", async () => {
      if (ok(await start())) {
        $("demo-table-details").open = false;
        runPoll();
      }
    });
  }
  $("stop-btn").addEventListener("click", async () => {
    if (ok(await bridge.stop_run())) runPoll();
  });
  $("log-close").addEventListener("click", () => {
    $("log-panel").hidden = true;
    state.activeLog = null;
    renderProgress(state.tasks);
  });
  $("error-banner").addEventListener("click", clearError);
}

function bindViewer() {
  $("fetch-btn").addEventListener("click", async () => {
    if (ok(await bridge.fetch_assets())) runPoll();
  });
  $("viewer-btn").addEventListener("click", async () => {
    if (state.viewerPending) return;
    state.viewerPending = true;
    updateButtons();
    try {
      if (ok(await bridge.toggle_viewer($("port-input").value))) runPoll();
    } finally {
      state.viewerPending = false;
      updateButtons();
    }
  });
  $("browser-btn").addEventListener("click", async () => {
    ok(await bridge.open_browser());
  });
}

function bind() {
  bindTabs();
  bindTable();
  bindFolders();
  bindTrim();
  bindActions();
  bindViewer();
  document.addEventListener("visibilitychange", () => {
    if (document.hidden) pausePoll();
    else if (isActive()) runPoll();
  });
}

async function init() {
  const s = await bridge.get_initial_state();
  if (ok(s)) {
    showFolders(s.folders);
    $("port-input").value = s.port || "";
    state.maxDemos = s.max_demos || 0;
    state.demos = s.demos || [];
    state.packs = s.packs || [];
    renderPacks();
    applyState(s);
    switchTab(state.tab);
  }
  /* Bind after the first state, so no control acts on empty values. */
  bind();
  schedulePoll();
}

if (document.readyState === "loading") {
  document.addEventListener("DOMContentLoaded", init, { once: true });
} else {
  init();
}
