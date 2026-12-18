import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { listen } from "@tauri-apps/api/event";
import { applySkin } from "./skins.js";
import { detectSystemLocale, setLocale, t } from "./i18n/index.js";

const glyphFor = (item) => {
  if (item.kind === "command") return "CMD";
  if (item.kind === "folder") return "DIR";
  if (item.kind === "app") return item.name.slice(0, 1).toUpperCase();
  if (!item.name.includes(".")) return "FILE";
  const ext = item.name.split(".").pop().toUpperCase();
  if (ext.length <= 3) return ext;
  return ext.slice(0, 2) + ext.slice(-1);
};

const scoreMatchRanges = (name, query) => {
  const q = query.trim().toLowerCase();
  const n = name.toLowerCase();
  if (!q) return [];
  if (n.startsWith(q)) return [[0, q.length]];
  const idx = n.indexOf(q);
  if (idx >= 0) return [[idx, idx + q.length]];

  let qi = 0;
  const ranges = [];
  let start = -1;
  for (let i = 0; i < n.length && qi < q.length; i += 1) {
    if (n[i] === q[qi]) {
      if (start < 0) start = i;
      qi += 1;
      if (qi === q.length || n[i + 1] !== q[qi]) {
        ranges.push([start, i + 1]);
        start = -1;
      }
    } else if (start >= 0) {
      ranges.push([start, i]);
      start = -1;
    }
  }
  return qi === q.length ? ranges : [];
};

const highlight = (text, ranges) => {
  if (!ranges.length) return escapeHtml(text);
  let out = "";
  let cursor = 0;
  for (const [a, b] of ranges) {
    out += escapeHtml(text.slice(cursor, a));
    out += `<mark>${escapeHtml(text.slice(a, b))}</mark>`;
    cursor = b;
  }
  out += escapeHtml(text.slice(cursor));
  return out;
};

const escapeHtml = (s) =>
  String(s)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");

const COMMANDS = [
  {
    id: "settings",
    nameKey: "cmd.settings",
    aliases: ["settings", "set", "选项", "设置", "設定"],
    meta: "/settings",
    run: async () => {
      await invoke("open_settings_window");
      await hidePalette();
    },
  },
  {
    id: "rebuild",
    nameKey: "cmd.rebuild",
    aliases: ["rebuild", "reindex", "重建", "索引"],
    meta: "/rebuild",
    run: async () => {
      await invoke("rebuild_index");
      showToast(t("index.rebuild.started"));
      await hidePalette();
    },
  },
  {
    id: "quit",
    nameKey: "cmd.quit",
    aliases: ["quit", "exit", "退出", "結束"],
    meta: "/quit",
    run: async () => {
      await invoke("quit_app");
    },
  },
  {
    id: "apps",
    nameKey: "cmd.apps",
    aliases: ["apps", "app", "应用", "應用"],
    meta: "@ / app:",
    run: async () => {
      input.value = "@";
      scheduleSearch();
      input.focus();
    },
  },
  {
    id: "folders",
    nameKey: "cmd.folders",
    aliases: ["folders", "folder", "dir", "文件夹", "資料夾"],
    meta: "# / folder:",
    run: async () => {
      input.value = "#";
      scheduleSearch();
      input.focus();
    },
  },
  {
    id: "docs",
    nameKey: "cmd.docs",
    aliases: ["docs", "doc", "文档", "文件"],
    meta: "doc:",
    run: async () => {
      input.value = "doc:";
      scheduleSearch();
      input.focus();
    },
  },
  {
    id: "pics",
    nameKey: "cmd.pics",
    aliases: ["pics", "pic", "images", "图片", "圖片"],
    meta: "pic:",
    run: async () => {
      input.value = "pic:";
      scheduleSearch();
      input.focus();
    },
  },
  {
    id: "help",
    nameKey: "cmd.help",
    aliases: ["help", "帮助", "說明", "?"],
    meta: "/help",
    run: async () => {
      input.value = "/";
      scheduleSearch();
      input.focus();
    },
  },
];

/** Expand @ / # / > prefixes into filter queries for backend. */
const expandQuery = (raw) => {
  const q = raw.trim();
  if (!q) return { mode: "idle", query: "" };

  if (q.startsWith("/")) {
    return { mode: "command", query: q.slice(1).trim().toLowerCase() };
  }

  // Single-char prefixes: @apps  #folders  >files
  if (q.startsWith("@")) {
    const rest = q.slice(1).trim();
    return { mode: "search", query: rest ? `app: ${rest}` : "app:", display: q };
  }
  if (q.startsWith("#")) {
    const rest = q.slice(1).trim();
    return { mode: "search", query: rest ? `folder: ${rest}` : "folder:", display: q };
  }
  if (q.startsWith(">")) {
    const rest = q.slice(1).trim();
    return { mode: "search", query: rest ? `file: ${rest}` : "file:", display: q };
  }

  return { mode: "search", query: q, display: q };
};

const matchCommands = (needle) => {
  const n = (needle || "").trim().toLowerCase();
  return COMMANDS.filter((cmd) => {
    if (!n) return true;
    return (
      cmd.id.includes(n) ||
      cmd.name.toLowerCase().includes(n) ||
      cmd.aliases.some((a) => a.toLowerCase().includes(n) || n.startsWith(a.toLowerCase()))
    );
  }).map((cmd) => ({
    kind: "command",
    name: t(cmd.nameKey),
    path: t("cmd.path"),
    meta: cmd.meta,
    score: 1000,
    section: "command",
    commandId: cmd.id,
  }));
};

const overlay = document.getElementById("overlay");
const input = document.getElementById("query");
const resultsEl = document.getElementById("results");
const countEl = document.getElementById("result-count");
const statusEl = document.getElementById("index-status");
const appWindow = getCurrentWindow();

let filtered = [];
let active = 0;
let searchToken = 0;
let debounceTimer = 0;
let currentMode = "idle";
let maxResults = 40;
let scopePath = "";
let scopeTitle = "";

const scopeBar = document.getElementById("scope-bar");
const scopeTitleEl = document.getElementById("scope-title");
const scopePathEl = document.getElementById("scope-path");
let defaultPlaceholder = t("palette.placeholder");
input.placeholder = defaultPlaceholder;

const setScope = (path, title) => {
  scopePath = path || "";
  scopeTitle = title || "";
  if (!scopePath) {
    scopeBar.hidden = true;
    if (!actionView) input.placeholder = defaultPlaceholder;
    return;
  }
  scopeTitleEl.textContent = scopeTitle || t("palette.scope.current");
  scopePathEl.textContent = scopePath;
  scopeBar.hidden = false;
  if (!actionView) input.placeholder = t("palette.placeholder.scope");
};

const toast = document.createElement("div");
toast.className = "toast";
document.body.appendChild(toast);
let toastTimer = 0;

const showToast = (msg) => {
  toast.textContent = msg;
  toast.classList.add("is-show");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => toast.classList.remove("is-show"), 1400);
};

const actionBar = document.getElementById("action-bar");
const actionBackBtn = document.getElementById("action-back");
const actionTitleEl = document.getElementById("action-title");
const actionSubEl = document.getElementById("action-sub");
const hintsEl = document.getElementById("hints");

let actionView = null;
let actionToken = 0;

const builtinActions = () => [
  { kind: "builtin", id: "open", label: t("palette.action.open") },
  { kind: "builtin", id: "reveal", label: t("palette.action.reveal") },
  { kind: "builtin", id: "copy", label: t("palette.action.copy") },
  { kind: "builtin", id: "cut", label: t("palette.action.cut") },
  { kind: "builtin", id: "copy-path", label: t("palette.action.copyPath") },
  { kind: "builtin", id: "copy-name", label: t("palette.action.copyName") },
];

const syncPaletteChrome = () => {
  defaultPlaceholder = t("palette.placeholder");
  if (!actionView) {
    input.placeholder = scopePath ? t("palette.placeholder.scope") : defaultPlaceholder;
  } else {
    input.placeholder = t("palette.placeholder.action");
  }
  actionBackBtn.textContent = t("palette.action.back");
  if (scopePath) scopeTitleEl.textContent = scopeTitle || t("palette.scope.current");
  hintsEl.innerHTML = actionView
    ? `<span><kbd>↑</kbd><kbd>↓</kbd> ${t("palette.hints.select")}</span><span><kbd>Enter</kbd> ${t("palette.hints.run")}</span><span><kbd>→</kbd> ${t("palette.hints.submenu")}</span><span><kbd>Esc</kbd> ${t("palette.hints.back")}</span>`
    : `<span><kbd>↑</kbd><kbd>↓</kbd> ${t("palette.hints.select")}</span><span><kbd>Enter</kbd> ${t("palette.hints.open")}</span><span><kbd>/</kbd> ${t("palette.hints.commands")}</span><span>${t("palette.hints.actions")}</span><span><kbd>Esc</kbd> ${t("palette.hints.close")}</span>`;
};

const setActionChrome = (on) => {
  actionBar.hidden = !on;
  syncPaletteChrome();
  actionBar.hidden = !on;
};

const focusInput = async () => {
  overlay.classList.add("is-open");
  actionView = null;
  setActionChrome(false);
  const grab = () => {
    input.focus({ preventScroll: true });
    if (document.activeElement !== input) input.focus();
  };
  grab();
  input.select();
  // Windows sometimes shows the shell without giving the webview focus yet.
  requestAnimationFrame(grab);
  setTimeout(grab, 30);
  setTimeout(grab, 120);
  setTimeout(grab, 260);
};

const hidePalette = async () => {
  actionView = null;
  setActionChrome(false);
  input.value = "";
  filtered = [];
  active = 0;
  currentMode = "idle";
  setScope("", "");
  renderRows([], "");
  try {
    await invoke("hide_window");
  } catch {
    await appWindow.hide();
  }
};

const sectionLabel = (section) => {
  if (section === "recent") return t("palette.section.recent");
  if (section === "apps") return t("palette.section.apps");
  if (section === "command") return t("palette.section.command");
  if (section === "here") return t("palette.section.here");
  if (section === "elsewhere") return t("palette.section.elsewhere");
  return "";
};

const renderRows = (items, query) => {
  filtered = items;
  if (active >= filtered.length) active = Math.max(0, filtered.length - 1);

  countEl.textContent = query || currentMode === "command" ? String(filtered.length) : filtered.length ? "" : "";

  if (!filtered.length) {
    let empty = t("palette.empty");
    if (currentMode === "command") empty = t("palette.empty.command");
    else if (query) empty = t("palette.empty.none");
    resultsEl.innerHTML = `<li class="empty" role="presentation">${empty}</li>`;
    return;
  }

  let lastSection = "";
  const grouped = filtered.some((it) => it.section === "here" || it.section === "elsewhere");
  const highlightQ =
    currentMode === "command"
      ? query
      : query.replace(/^[@#>]/, "").replace(/^(app|folder|file|doc|pic|video|audio):\s*/i, "");

  resultsEl.innerHTML = filtered
    .map((item, i) => {
      const ranges = scoreMatchRanges(item.name, highlightQ);
      const activeClass = i === active ? " is-active" : "";
      const section = item.section || (query ? "result" : "recent");
      let label = "";
      if ((grouped || currentMode === "command" || !query) && section !== lastSection) {
        const text = sectionLabel(section);
        if (text) {
          label = `<li class="results__label" role="presentation">${text}</li>`;
        }
        lastSection = section;
      }
      return `${label}<li class="result${activeClass}" role="option" aria-selected="${i === active}" data-index="${i}">
        <div class="result__glyph" data-kind="${escapeHtml(item.kind)}">${escapeHtml(glyphFor(item))}</div>
        <div class="result__main">
          <div class="result__name">${highlight(item.name, ranges)}</div>
          <div class="result__path">${escapeHtml(item.path)}</div>
        </div>
        <div class="result__meta">${escapeHtml(item.meta)}</div>
      </li>`;
    })
    .join("");

  resultsEl.querySelector(".result.is-active")?.scrollIntoView({ block: "nearest" });
};

const refreshStatus = async () => {
  try {
    const status = await invoke("index_status");
    statusEl.textContent = status.scanning
      ? t("palette.index.scanning", { count: status.count })
      : t("palette.index.ready", { count: status.count });
  } catch {
    statusEl.textContent = "";
  }
};

const runSearch = async () => {
  if (actionView) return;
  const raw = input.value;
  const expanded = expandQuery(raw);
  const token = ++searchToken;
  currentMode = expanded.mode;

  if (expanded.mode === "command") {
    const items = matchCommands(expanded.query);
    if (token !== searchToken) return;
    renderRows(items, expanded.query);
    return;
  }

  try {
    const items = await invoke("search", {
      query: expanded.query,
      limit: maxResults,
      scope: scopePath || null,
    });
    if (token !== searchToken) return;
    renderRows(items, expanded.display || expanded.query);
  } catch (err) {
    if (token !== searchToken) return;
    console.error(err);
    resultsEl.innerHTML = `<li class="empty" role="presentation">${t("palette.empty.searchFail")}</li>`;
  }
};

const scheduleSearch = () => {
  active = 0;
  clearTimeout(debounceTimer);
  debounceTimer = setTimeout(runSearch, 50);
};

const activate = (index) => {
  if (!filtered.length) return;
  active = (index + filtered.length) % filtered.length;
  renderRows(filtered, input.value.trim());
};

const openHit = async (hit, mode = "open") => {
  if (!hit) return;
  if (hit.kind === "command") {
    const cmd = COMMANDS.find((c) => c.id === hit.commandId);
    if (cmd) await cmd.run();
    return;
  }
  try {
    if (mode === "reveal") {
      await invoke("reveal_path", { path: hit.path });
    } else {
      await invoke("open_path", { path: hit.path });
    }
    await hidePalette();
  } catch (err) {
    showToast(`失败：${err}`);
  }
};

const openItem = async (mode = "open") => {
  await openHit(filtered[active], mode);
};

const shellRows = (nodes) =>
  (nodes || []).map((item) => {
    if (item.separator) return { kind: "sep" };
    const children = item.children || [];
    return {
      kind: "shell",
      label: item.label,
      enabled: item.enabled !== false,
      verb: item.verb || "",
      indexPath: item.indexPath || [],
      submenu: !!item.submenu || children.length > 0,
      children,
    };
  });

const currentActionRows = () => {
  const filter = (actionView?.filter || "").trim().toLowerCase();
  let rows;
  if (!actionView.stack.length) {
    rows = [
      { kind: "label", label: t("palette.action.section") },
      ...builtinActions(),
      { kind: "label", label: t("palette.action.shell") },
    ];
    if (actionView.loading) rows.push({ kind: "note", label: t("palette.action.loading") });
    else if (actionView.error) rows.push({ kind: "note", label: actionView.error });
    else if (!actionView.shell.length) rows.push({ kind: "note", label: t("palette.action.emptyShell") });
    else rows.push(...shellRows(actionView.shell));
  } else {
    const top = actionView.stack[actionView.stack.length - 1];
    rows = shellRows(top.items);
    if (!rows.some((row) => row.kind === "shell")) {
      rows.push({ kind: "note", label: t("palette.action.emptySub") });
    }
  }
  if (!filter) return rows;
  return rows.filter(
    (row) =>
      (row.kind === "builtin" || row.kind === "shell") &&
      String(row.label || "").toLowerCase().includes(filter)
  );
};

const selectableOf = (rows) =>
  rows
    .map((row, index) => ({ row, index }))
    .filter(({ row }) => (row.kind === "builtin" || row.kind === "shell") && row.enabled !== false);

const renderActions = () => {
  if (!actionView) return;
  const rows = currentActionRows();
  const selectable = selectableOf(rows);
  if (actionView.active >= selectable.length) actionView.active = Math.max(0, selectable.length - 1);
  const activeRow = selectable[actionView.active]?.index;
  const stack = actionView.stack;
  actionTitleEl.textContent = stack.length ? stack[stack.length - 1].title : actionView.hit.name;
  actionSubEl.textContent = stack.length ? actionView.hit.name : actionView.hit.path;
  countEl.textContent = selectable.length ? String(selectable.length) : "";
  if (!rows.length) {
    resultsEl.innerHTML = `<li class="empty" role="presentation">${t("palette.action.noMatch")}</li>`;
    return;
  }
  resultsEl.innerHTML = rows
    .map((row, i) => {
      if (row.kind === "label") return `<li class="results__label" role="presentation">${escapeHtml(row.label)}</li>`;
      if (row.kind === "sep") return `<li class="action-sep" role="presentation"></li>`;
      if (row.kind === "note") return `<li class="action-note" role="presentation">${escapeHtml(row.label)}</li>`;
      const on = i === activeRow ? " is-active" : "";
      const dis = row.enabled === false ? " is-disabled" : "";
      const sel = selectable.findIndex((item) => item.index === i);
      const attr = sel >= 0 ? ` data-action="${sel}"` : "";
      const chev = row.submenu ? `<span class="action__chev">›</span>` : "<span></span>";
      return `<li class="action${on}${dis}" role="option"${attr}><span class="action__label">${escapeHtml(row.label)}</span>${chev}</li>`;
    })
    .join("");
  resultsEl.querySelector(".action.is-active")?.scrollIntoView({ block: "nearest" });
};

const actionBack = () => {
  if (!actionView) return;
  if (actionView.stack.length) {
    actionView.stack.pop();
    actionView.active = 0;
    actionView.filter = "";
    input.value = "";
    renderActions();
    input.focus();
    return;
  }
  const query = actionView.savedQuery || "";
  actionView = null;
  setActionChrome(false);
  input.value = query;
  input.focus();
  const n = input.value.length;
  input.setSelectionRange(n, n);
  runSearch();
};

const drillAction = (row) => {
  actionView.stack.push({ title: row.label, items: row.children || [] });
  actionView.active = 0;
  actionView.filter = "";
  input.value = "";
  renderActions();
};

const runAction = async (sel) => {
  if (!actionView) return;
  const row = selectableOf(currentActionRows())[sel]?.row;
  if (!row) return;
  if (row.submenu) {
    drillAction(row);
    return;
  }
  const hit = actionView.hit;
  try {
    if (row.kind === "builtin") {
      if (row.id === "open") return openHit(hit, "open");
      if (row.id === "reveal") return openHit(hit, "reveal");
      if (row.id === "copy-path" || row.id === "copy-name") {
        const text = row.id === "copy-path" ? hit.path : hit.name;
        await invoke("copy_path", { path: text });
        showToast(row.id === "copy-path" ? "已复制路径" : "已复制名称");
        return;
      }
      if (row.id === "copy" || row.id === "cut") {
        await invoke("invoke_shell_menu", { path: hit.path, verb: row.id, extended: actionView.extended });
        showToast(row.id === "copy" ? "已复制" : "已剪切");
        return;
      }
    }
    if (row.kind === "shell") {
      await invoke("invoke_shell_menu", {
        path: hit.path,
        indexPath: row.indexPath,
        verb: row.verb || null,
        extended: actionView.extended,
      });
      await hidePalette();
    }
  } catch (err) {
    showToast(String(err));
  }
};

const openActions = async (hit, extended) => {
  const token = ++actionToken;
  actionView = {
    token,
    hit,
    savedQuery: input.value,
    extended: !!extended,
    stack: [],
    shell: [],
    loading: true,
    error: "",
    active: 0,
    filter: "",
  };
  input.value = "";
  setActionChrome(true);
  renderActions();
  input.focus();
  try {
    const shell = await invoke("list_shell_menu", { path: hit.path, extended: !!extended });
    if (!actionView || actionView.token !== token) return;
    actionView.shell = Array.isArray(shell) ? shell : [];
    actionView.loading = false;
    renderActions();
  } catch (err) {
    if (!actionView || actionView.token !== token) return;
    actionView.loading = false;
    actionView.error = String(err);
    renderActions();
  }
};

resultsEl.addEventListener("pointerdown", (e) => {
  if (actionView) {
    const row = e.target.closest("[data-action]");
    if (!row || e.button !== 0) return;
    actionView.active = Number(row.dataset.action);
    renderActions();
    runAction(actionView.active);
    return;
  }
  const row = e.target.closest(".result");
  if (!row) return;
  active = Number(row.dataset.index);
  renderRows(filtered, input.value.trim());

  if (e.button !== 0) return;
  openItem("open");
});

resultsEl.addEventListener("contextmenu", (e) => {
  e.preventDefault();
  if (actionView) return;
  const row = e.target.closest(".result");
  if (!row) return;
  active = Number(row.dataset.index);
  renderRows(filtered, input.value.trim());
  const hit = filtered[active];
  if (!hit || hit.kind === "command") return;
  openActions(hit, e.shiftKey);
});

actionBackBtn.addEventListener("click", (e) => {
  e.preventDefault();
  actionBack();
});

input.addEventListener("input", () => {
  if (actionView) {
    actionView.filter = input.value;
    actionView.active = 0;
    renderActions();
    return;
  }
  scheduleSearch();
});

window.addEventListener("keydown", (e) => {
  if (actionView) {
    if (
      e.key === "Escape" ||
      (e.key === "Backspace" && input.value === "") ||
      (e.key === "ArrowLeft" && input.value === "")
    ) {
      e.preventDefault();
      actionBack();
      return;
    }
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const n = selectableOf(currentActionRows()).length;
      if (!n) return;
      actionView.active = e.key === "ArrowDown" ? (actionView.active + 1) % n : (actionView.active - 1 + n) % n;
      renderActions();
      return;
    }
    if (e.key === "ArrowRight") {
      const row = selectableOf(currentActionRows())[actionView.active]?.row;
      const atEnd = (input.selectionStart ?? 0) === input.value.length;
      if (row?.submenu && atEnd) {
        e.preventDefault();
        drillAction(row);
      }
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      runAction(actionView.active);
      return;
    }
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && !window.getSelection()?.toString()) {
      e.preventDefault();
      invoke("copy_path", { path: actionView.hit.path })
        .then(() => showToast("已复制路径"))
        .catch((err) => showToast(`复制失败：${err}`));
    }
    return;
  }

  if (e.key === "Escape") {
    e.preventDefault();
    hidePalette();
    return;
  }

  if (e.key === "ArrowDown") {
    e.preventDefault();
    activate(active + 1);
    return;
  }

  if (e.key === "ArrowUp") {
    e.preventDefault();
    activate(active - 1);
    return;
  }

  if (e.key === "Enter") {
    e.preventDefault();
    openItem(e.ctrlKey || e.metaKey ? "reveal" : "open");
    return;
  }

  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "c" && !window.getSelection()?.toString()) {
    const hit = filtered[active];
    if (!hit || hit.kind === "command") return;
    e.preventDefault();
    invoke("copy_path", { path: hit.path })
      .then(() => showToast(`已复制：${hit.path}`))
      .catch((err) => showToast(`复制失败：${err}`));
  }
});

const loadSkinFromConfig = async () => {
  try {
    const cfg = await invoke("get_config");
    applySkin(cfg.skin || "midnight");
    maxResults = cfg.maxResults || 40;
    const loc =
      cfg.locale && cfg.locale !== "system"
        ? cfg.locale
        : await invoke("resolved_locale").catch(() => detectSystemLocale());
    setLocale(loc);
    syncPaletteChrome();
  } catch {
    setLocale(detectSystemLocale());
    applySkin("midnight");
    syncPaletteChrome();
  }
};

listen("palette-dismissed", () => {
  actionView = null;
  setActionChrome(false);
  input.value = "";
  filtered = [];
  active = 0;
  currentMode = "idle";
  setScope("", "");
  renderRows([], "");
});

listen("palette-shown", async (ev) => {
  await loadSkinFromConfig();
  actionView = null;
  setActionChrome(false);
  const quick = ev.payload?.quick;
  if (quick) {
    setScope(quick.path || "", quick.title || "");
    overlay.classList.add("is-open");
    input.value = quick.seed || "";
    const n = input.value.length;
    const grab = () => {
      input.focus({ preventScroll: true });
      input.setSelectionRange(n, n);
    };
    grab();
    requestAnimationFrame(grab);
    setTimeout(grab, 30);
    setTimeout(grab, 120);
    setTimeout(grab, 260);
  } else {
    setScope("", "");
    await focusInput();
  }
  await runSearch();
  await refreshStatus();
});

listen("quick-append", (ev) => {
  const ch = ev.payload?.ch;
  if (!ch || actionView) return;
  if (!scopePath && !ev.payload?.force) return;
  const start = input.selectionStart ?? input.value.length;
  const end = input.selectionEnd ?? input.value.length;
  input.value = input.value.slice(0, start) + ch + input.value.slice(end);
  const n = start + String(ch).length;
  input.setSelectionRange(n, n);
  scheduleSearch();
});

listen("quick-scope", (ev) => {
  if (actionView) return;
  const path = ev.payload?.path;
  if (!path) return;
  setScope(path, ev.payload?.title || "");
  runSearch();
});

listen("index-updated", async () => {
  await refreshStatus();
  await runSearch();
});

listen("config-updated", async (ev) => {
  const cfg = ev.payload;
  if (cfg?.skin) applySkin(cfg.skin);
  if (cfg?.maxResults) maxResults = cfg.maxResults;
  if (cfg?.locale) {
    setLocale(cfg.locale === "system" ? detectSystemLocale() : cfg.locale);
    syncPaletteChrome();
  }
});

(async () => {
  await loadSkinFromConfig();
  await focusInput();
  await runSearch();
  await refreshStatus();
  setInterval(refreshStatus, 2000);
})();
