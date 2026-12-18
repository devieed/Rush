const ITEMS = [
  { kind: "app", name: "Visual Studio Code", path: "C:\\Users\\albio\\AppData\\Local\\Programs\\Microsoft VS Code", meta: "应用" },
  { kind: "app", name: "Windows Terminal", path: "C:\\Program Files\\WindowsApps\\Microsoft.WindowsTerminal", meta: "应用" },
  { kind: "app", name: "Notion", path: "C:\\Users\\albio\\AppData\\Local\\Programs\\Notion", meta: "应用" },
  { kind: "folder", name: "rush", path: "D:\\project\\rush", meta: "文件夹" },
  { kind: "folder", name: "Documents", path: "C:\\Users\\albio\\Documents", meta: "文件夹" },
  { kind: "folder", name: "Downloads", path: "C:\\Users\\albio\\Downloads", meta: "文件夹" },
  { kind: "folder", name: "src", path: "D:\\project\\rush\\src", meta: "文件夹" },
  { kind: "file", name: "Cargo.toml", path: "D:\\project\\rush\\Cargo.toml", meta: "TOML" },
  { kind: "file", name: "readme.md", path: "D:\\project\\rush\\readme.md", meta: "MD" },
  { kind: "file", name: "main.rs", path: "D:\\project\\rush\\src\\main.rs", meta: "RS" },
  { kind: "file", name: "listary-notes.txt", path: "D:\\notes\\listary-notes.txt", meta: "TXT" },
  { kind: "file", name: "设计草案.fig", path: "D:\\design\\设计草案.fig", meta: "FIG" },
  { kind: "file", name: "季度报告-2026.pdf", path: "D:\\Work\\报告\\季度报告-2026.pdf", meta: "PDF" },
  { kind: "file", name: "invoice-april.xlsx", path: "D:\\Work\\Finance\\invoice-april.xlsx", meta: "XLSX" },
  { kind: "file", name: "screenshot-ui.png", path: "D:\\project\\rush\\assets\\screenshot-ui.png", meta: "PNG" },
  { kind: "file", name: "hotkeys.json", path: "D:\\project\\rush\\config\\hotkeys.json", meta: "JSON" },
  { kind: "folder", name: "ui-prototype", path: "D:\\project\\rush\\ui-prototype", meta: "文件夹" },
  { kind: "file", name: "styles.css", path: "D:\\project\\rush\\ui-prototype\\styles.css", meta: "CSS" },
  { kind: "file", name: "app.js", path: "D:\\project\\rush\\ui-prototype\\app.js", meta: "JS" },
  { kind: "app", name: "Spotify", path: "C:\\Users\\albio\\AppData\\Roaming\\Spotify", meta: "应用" },
];

const glyphFor = (item) => {
  if (item.kind === "folder") return "DIR";
  if (item.kind === "app") return item.name.slice(0, 1).toUpperCase();
  if (!item.name.includes(".")) return "FILE";
  const ext = item.name.split(".").pop().toUpperCase();
  if (ext.length <= 3) return ext;
  return ext.slice(0, 2) + ext.slice(-1);
};

const scoreMatch = (item, query) => {
  const q = query.trim().toLowerCase();
  if (!q) return { score: 1, ranges: [] };

  const name = item.name.toLowerCase();
  const path = item.path.toLowerCase();
  const hay = `${name} ${path}`;

  if (name.startsWith(q)) return { score: 100 - q.length, ranges: [[0, q.length]] };

  const idx = name.indexOf(q);
  if (idx >= 0) return { score: 80 - idx, ranges: [[idx, idx + q.length]] };

  // simple subsequence fuzzy
  let qi = 0;
  const ranges = [];
  let start = -1;
  for (let i = 0; i < name.length && qi < q.length; i += 1) {
    if (name[i] === q[qi]) {
      if (start < 0) start = i;
      qi += 1;
      if (qi === q.length || name[i + 1] !== q[qi]) {
        ranges.push([start, i + 1]);
        start = -1;
      }
    } else if (start >= 0) {
      ranges.push([start, i]);
      start = -1;
    }
  }
  if (qi === q.length) return { score: 40 - ranges.length * 2, ranges };

  if (hay.includes(q)) return { score: 20, ranges: [] };
  return { score: 0, ranges: [] };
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
  s.replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");

const overlay = document.getElementById("overlay");
const input = document.getElementById("query");
const resultsEl = document.getElementById("results");
const countEl = document.getElementById("result-count");

let filtered = [];
let active = 0;
let open = true;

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

const setOpen = (next) => {
  open = next;
  overlay.classList.toggle("is-open", open);
  if (open) {
    input.focus();
    input.select();
  } else {
    input.blur();
  }
};

const RECENT = [
  "Visual Studio Code",
  "rush",
  "main.rs",
  "Cargo.toml",
  "Documents",
  "Windows Terminal",
  "季度报告-2026.pdf",
  "ui-prototype",
];

const render = () => {
  const q = input.value.trim();
  let ranked;

  if (!q) {
    ranked = RECENT.map((name) => {
      const item = ITEMS.find((x) => x.name === name);
      return item ? { item, score: 1, ranges: [] } : null;
    }).filter(Boolean);
  } else {
    ranked = ITEMS.map((item) => ({ item, ...scoreMatch(item, q) }))
      .filter((x) => x.score > 0)
      .sort((a, b) => b.score - a.score || a.item.name.localeCompare(b.item.name));
  }

  filtered = ranked;
  if (active >= filtered.length) active = Math.max(0, filtered.length - 1);

  countEl.textContent = q ? String(filtered.length) : "最近";

  if (!filtered.length) {
    resultsEl.innerHTML = `<li class="empty" role="presentation">没有匹配结果</li>`;
    return;
  }

  const header = q
    ? ""
    : `<li class="results__label" role="presentation">最近使用</li>`;

  resultsEl.innerHTML =
    header +
    filtered
      .map(({ item, ranges }, i) => {
        const activeClass = i === active ? " is-active" : "";
        return `<li class="result${activeClass}" role="option" aria-selected="${i === active}" data-index="${i}">
        <div class="result__glyph" data-kind="${item.kind}">${escapeHtml(glyphFor(item))}</div>
        <div class="result__main">
          <div class="result__name">${highlight(item.name, ranges)}</div>
          <div class="result__path">${escapeHtml(item.path)}</div>
        </div>
        <div class="result__meta">${escapeHtml(item.meta)}</div>
      </li>`;
      })
      .join("");

  const activeRow = resultsEl.querySelector(".result.is-active");
  activeRow?.scrollIntoView({ block: "nearest" });
};

const activate = (index) => {
  if (!filtered.length) return;
  active = (index + filtered.length) % filtered.length;
  render();
};

const openItem = (mode = "open") => {
  const hit = filtered[active];
  if (!hit) return;
  const verb = mode === "reveal" ? "所在目录" : "打开";
  showToast(`${verb}：${hit.item.name}`);
};

resultsEl.addEventListener("pointerdown", (e) => {
  const row = e.target.closest(".result");
  if (!row) return;
  active = Number(row.dataset.index);
  render();
  openItem("open");
});

input.addEventListener("input", () => {
  active = 0;
  render();
});

window.addEventListener("keydown", (e) => {
  if ((e.ctrlKey || e.metaKey) && e.code === "Space") {
    e.preventDefault();
    setOpen(!open);
    return;
  }

  if (!open) return;

  if (e.key === "Escape") {
    e.preventDefault();
    setOpen(false);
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

  if (e.key === "Tab") {
    e.preventDefault();
    showToast("动作面板：打开 / 复制路径 / 终端中打开（占位）");
  }
});

render();
input.focus();
