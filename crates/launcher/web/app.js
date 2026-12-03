"use strict";

/* Launcher frontend: tab state, sortable table, on-demand poll loop. */

const POLL_FAST_MS = 150;
const POLL_IDLE_MS = 250;
const MAX_LOG_CHARS = 200000;

const state = {
  tab: "export",
  demos: [],
  tasks: [],
  sortKey: "name",
  sortDir: 1,
  selected: new Set(),
  extractKind: "chat",
  trimStart: "",
  trimEnd: "",
  trimStyle: "synthetic",
  busy: false,
  viewerRunning: false,
  fetchActive: false,
  assetsChecking: false,
  assetsOk: null,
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
  set_folders: (demoDir, outputDir) => call("set_folders", { demo_dir: demoDir, output_dir: outputDir }),
  start_export: (demoNames) => call("start_export", { demo_names: demoNames }),
  start_extract: (demoNames, extractKind) => call("start_extract", { demo_names: demoNames, extract_kind: extractKind }),
  start_trim: (demoName, startSec, endSec, style) => call("start_trim", { demo_name: demoName, start_sec: startSec, end_sec: endSec, style }),
  stop_run: () => call("stop_run"),
  close_window: () => call("close_window"),
  poll_state: () => call("poll_state"),
  get_task_log: (demoName) => call("get_task_log", { demo_name: demoName }),
  fetch_assets: () => call("fetch_assets"),
  toggle_viewer: (portStr) => call("toggle_viewer", { port_str: portStr }),
  open_browser: () => call("open_browser"),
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
    tr.append(tdC, tdN, tdD, tdS);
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
  $("demo-table-summary").textContent = `DEMO FILES (${state.selected.size}/${max} selected)`;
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

function toggleSelect(name, on) {
  if (state.tab === "trim") {
    state.selected.clear();
    if (on) state.selected.add(name);
  } else if (on) {
    if (state.selected.size >= state.maxDemos) return;
    state.selected.add(name);
  } else {
    state.selected.delete(name);
  }
  renderTable();
}

function tabDescriptions() {
  const n = state.maxDemos;
  return {
    export: `Select demo files below to export them as .rustreplay files for the browser viewer. Up to ${n} files can be exported in one batch.`,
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
  const selectable = n >= 1 && n <= state.maxDemos;
  $("export-btn").disabled = state.busy || !selectable;
  $("extract-btn").disabled = state.busy || !selectable;
  $("trim-btn").disabled = state.busy || n !== 1;
  const canStartViewer = state.viewerRunning || (!state.fetchActive && !state.assetsChecking && state.assetsOk === true);
  $("viewer-btn").disabled = state.viewerPending || !canStartViewer;
  $("stop-btn").hidden = !state.busy;
  document.querySelectorAll(".btn-tab").forEach((b) => { b.disabled = state.busy; });
  document.querySelectorAll('#trim-style-group input, input[name="extract-kind"]').forEach((r) => { r.disabled = state.busy; });
  $("demo-browse").disabled = state.busy;
  $("output-browse").disabled = state.busy;
  $("demo-dir").disabled = state.busy;
  $("output-dir").disabled = state.busy;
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
  const a = s.assets || {};
  state.fetchActive = !!a.fetch_active;
  state.assetsChecking = a.checking === true;
  state.assetsOk = a.ok === true ? true : a.ok === false ? false : null;
  const assetsEl = $("assets-status");
  assetsEl.textContent = a.status_text || "";
  assetsEl.className = "status" + (a.ok === true ? " ok" : a.ok === false ? " err" : "");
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
  /* The table row and select-all disabled state follow the busy flag. */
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
  return state.busy || state.fetchActive || state.assetsChecking || state.viewerRunning;
}

function schedulePoll() {
  if (pollTimer !== null || document.hidden || !isActive()) return;
  const delay = state.busy || state.fetchActive || state.assetsChecking ? POLL_FAST_MS : POLL_IDLE_MS;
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

async function syncFolders() {
  const reply = await bridge.set_folders($("demo-dir").value, $("output-dir").value);
  if (!ok(reply)) return;
  $("demo-dir").value = reply.demo_dir;
  $("output-dir").value = reply.output_dir;
  state.demos = reply.demos || [];
  const names = new Set(state.demos.map((demo) => demo.name));
  state.selected = new Set([...state.selected].filter((name) => names.has(name)));
  renderTable();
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
  $("demo-browse").addEventListener("click", async () => {
    const reply = await bridge.browse_folder("demo", $("demo-dir").value);
    if (!ok(reply)) return;
    $("demo-dir").value = reply.path;
    state.demos = reply.demos || [];
    state.selected.clear();
    renderTable();
  });
  $("output-browse").addEventListener("click", async () => {
    const reply = await bridge.browse_folder("output", $("output-dir").value);
    if (!ok(reply)) return;
    $("output-dir").value = reply.path;
  });
  for (const id of ["demo-dir", "output-dir"]) {
    $(id).addEventListener("change", syncFolders);
    $(id).addEventListener("keydown", (e) => { if (e.key === "Enter") syncFolders(); });
  }
}

function bindTrim() {
  document.querySelectorAll('input[name="extract-kind"]').forEach((r) => r.addEventListener("change", () => { state.extractKind = r.value; }));
  document.querySelectorAll('input[name="trim-style"]').forEach((r) => r.addEventListener("change", () => { state.trimStyle = r.value; }));
  $("trim-start").addEventListener("input", (e) => { state.trimStart = e.target.value; });
  $("trim-end").addEventListener("input", (e) => { state.trimEnd = e.target.value; });
}

function bindActions() {
  for (const [id, start] of [
    ["export-btn", () => bridge.start_export([...state.selected])],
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
    $("demo-dir").value = s.demo_dir || "";
    $("output-dir").value = s.output_dir || "";
    $("port-input").value = s.port || "";
    state.maxDemos = s.max_demos || 0;
    state.demos = s.demos || [];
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
