import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SKINS, applySkin } from "./skins.js";
import { LOCALES, applyDom, detectSystemLocale, getLocale, setLocale, t } from "./i18n/index.js";

const $ = (id) => document.getElementById(id);

/** Unlock settings even if indexing is still running (large disks). */
const INDEX_LOCK_TIMEOUT_MS = 120_000;

let mode = "tap";
let listening = false;
let selectedSkin = "midnight";
let localePref = "system";
let settingsLocked = false;
let lockStartedAt = 0;
let sawScanning = false;
let firstLaunchDone = false;
let trayTipShown = false;

const navItems = document.querySelectorAll(".nav__item");
const panels = {
  appearance: $("panel-appearance"),
  general: $("panel-general"),
  summon: $("panel-summon"),
  index: $("panel-index"),
  ignore: $("panel-ignore"),
  search: $("panel-search"),
};

navItems.forEach((btn) => {
  btn.addEventListener("click", () => {
    if (settingsLocked) return;
    navItems.forEach((b) => b.classList.remove("is-active"));
    btn.classList.add("is-active");
    const id = btn.dataset.panel;
    Object.entries(panels).forEach(([key, el]) => {
      el.classList.toggle("is-active", key === id);
    });
  });
});

const segBtns = document.querySelectorAll(".seg__btn");
const setMode = (next) => {
  mode = next;
  segBtns.forEach((b) => b.classList.toggle("is-active", b.dataset.mode === next));
  $("mode-tap").classList.toggle("is-hidden", next !== "tap");
  $("mode-shortcut").classList.toggle("is-hidden", next !== "shortcut");
};
segBtns.forEach((btn) => {
  btn.addEventListener("click", () => {
    if (settingsLocked) return;
    setMode(btn.dataset.mode);
  });
});

const syncRescanUi = () => {
  const m = $("rescan-mode").value;
  $("rescan-interval-wrap").classList.toggle("is-hidden", m !== "interval");
};
$("rescan-mode").addEventListener("change", syncRescanUi);

const lines = (text) =>
  text
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter(Boolean);

const fillLocaleSelect = () => {
  const sel = $("locale");
  const resolved = getLocale();
  sel.innerHTML = [
    `<option value="system">System (${LOCALES.find((l) => l.id === detectSystemLocale())?.name || resolved})</option>`,
    ...LOCALES.map((l) => `<option value="${l.id}">${l.name}</option>`),
  ].join("");
  sel.value = localePref === "system" || !localePref ? "system" : localePref;
};

const refreshI18n = () => {
  document.documentElement.lang = getLocale();
  document.title = t("settings.title");
  applyDom(document);
  fillLocaleSelect();
  renderSkins();
  $("btn-bind").textContent = listening ? t("summon.bind.listening") : t("summon.bind");
};

const renderSkins = () => {
  const grid = $("skin-grid");
  grid.innerHTML = SKINS.map((skin) => {
    const active = skin.id === selectedSkin ? " is-active" : "";
    const [a, b, c] = skin.preview;
    const name = t(`skin.${skin.id}`);
    const desc = t(`skin.${skin.id}.desc`);
    return `<button type="button" class="skin-card${active}" data-skin="${skin.id}" ${settingsLocked ? "disabled" : ""}>
      <div class="skin-card__swatch" aria-hidden="true">
        <span style="background:${a}"></span>
        <span style="background:${b}"></span>
        <span style="background:${c}"></span>
      </div>
      <div class="skin-card__name">${name}</div>
      <div class="skin-card__desc">${desc}</div>
    </button>`;
  }).join("");

  grid.querySelectorAll(".skin-card").forEach((card) => {
    card.addEventListener("click", async () => {
      if (settingsLocked) return;
      selectedSkin = card.dataset.skin;
      applySkin(selectedSkin, { settings: true });
      renderSkins();
      $("save-status").textContent = t("save.preview", {
        skin: t(`skin.${selectedSkin}`),
      });
    });
  });
};

const setSettingsLocked = (locked) => {
  settingsLocked = locked;
  const overlay = $("index-lock");
  overlay.hidden = !locked;
  document.body.classList.toggle("is-locked", locked);
  const root = $("settings-main");
  root.querySelectorAll("input, textarea, select, button").forEach((el) => {
    if (el.id === "tray-tip-ok") return;
    el.disabled = locked;
  });
  document.querySelectorAll(".nav__item").forEach((el) => {
    el.disabled = locked;
  });
  renderSkins();
};

const codeToName = (e) => {
  const c = e.code || "";
  if (c === "ControlLeft" || c === "ControlRight") return "Ctrl";
  if (c === "AltLeft" || c === "AltRight") return "Alt";
  if (c === "ShiftLeft" || c === "ShiftRight") return "Shift";
  if (c === "MetaLeft" || c === "MetaRight") return "Win";
  if (c === "Space") return "Space";
  if (c === "CapsLock") return "CapsLock";
  if (c === "Tab") return "Tab";
  if (/^Key[A-Z]$/.test(c)) return c.slice(3);
  if (/^Digit[0-9]$/.test(c)) return c.slice(5);
  if (e.key === "Control") return "Ctrl";
  if (e.key === "Alt") return "Alt";
  if (e.key === "Shift") return "Shift";
  if (e.key === "Meta") return "Win";
  if (e.key === " ") return "Space";
  if (e.key && e.key.length === 1) return e.key.toUpperCase();
  return null;
};

const setListening = async (on) => {
  if (settingsLocked && on) return;
  listening = on;
  $("bind-key").classList.toggle("is-listening", on);
  $("btn-bind").textContent = on ? t("summon.bind.listening") : t("summon.bind");
  $("btn-bind").classList.toggle("is-danger", on);
  $("bind-hint").textContent = on ? t("summon.bind.prompt") : t("summon.bind.hint");
  try {
    if (on) await invoke("start_gesture_capture");
    else await invoke("cancel_gesture_capture");
  } catch {
    // ignore
  }
};

const onCaptureKeyDown = (e) => {
  if (!listening) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape") setListening(false);
};

const onCaptureKeyUp = (e) => {
  if (!listening) return;
  e.preventDefault();
  e.stopPropagation();
  if (e.key === "Escape") {
    setListening(false);
    return;
  }
  const name = codeToName(e);
  if (!name) {
    $("bind-hint").textContent = t("summon.bind.unsupported");
    return;
  }
  $("bind-key").textContent = name;
  setListening(false);
};

window.addEventListener("keydown", onCaptureKeyDown, true);
window.addEventListener("keyup", onCaptureKeyUp, true);

const fillForm = (cfg) => {
  selectedSkin = cfg.skin || "midnight";
  localePref = cfg.locale || "system";
  firstLaunchDone = !!cfg.firstLaunchDone;
  trayTipShown = !!cfg.trayTipShown;
  const resolved =
    !localePref || localePref === "system" ? detectSystemLocale() : localePref;
  setLocale(resolved);
  applySkin(selectedSkin, { settings: true });
  refreshI18n();

  $("launch-at-startup").checked = !!cfg.launchAtStartup;
  $("hide-on-blur").checked = cfg.hideOnBlur !== false;
  $("open-folder-enabled").checked = !!cfg.openFolder?.enabled;
  $("open-folder-path").value = cfg.openFolder?.path || "";
  $("open-folder-args").value = cfg.openFolder?.args || "%1";

  $("summon-enabled").checked = cfg.summon?.enabled !== false;
  $("disable-fullscreen").checked = cfg.summon?.disableInFullscreen !== false;
  setMode(cfg.summon?.mode || "tap");
  $("bind-key").textContent = cfg.summon?.key || "Ctrl";
  $("tap-count").value = cfg.summon?.taps ?? 2;
  $("tap-window").value = cfg.summon?.windowMs ?? 400;
  $("shortcut-input").value = cfg.summon?.shortcut || "Ctrl+Shift+Space";

  $("roots").value = (cfg.roots || []).join("\n");
  $("rescan-mode").value = cfg.rescanMode || "auto";
  $("rescan-interval").value = cfg.rescanIntervalMinutes ?? 60;
  syncRescanUi();

  $("ignore-paths").value = (cfg.ignorePaths || []).join("\n");
  $("ignore-names").value = (cfg.ignoreNames || []).join("\n");

  $("max-results").value = cfg.maxResults ?? 40;
  $("enable-filters").checked = cfg.enableTypeFilters !== false;
  $("quick-enabled").checked = cfg.quickType?.enabled !== false;
  $("quick-desktop").checked = cfg.quickType?.allowDesktop !== false;
  $("quick-blocked").value = (cfg.quickType?.blockedPaths || []).join("\n");
};

const readForm = () => ({
  skin: selectedSkin,
  locale: $("locale").value || "system",
  firstLaunchDone,
  trayTipShown,
  roots: lines($("roots").value),
  launchAtStartup: $("launch-at-startup").checked,
  hideOnBlur: $("hide-on-blur").checked,
  maxResults: Number($("max-results").value) || 40,
  openFolder: {
    enabled: $("open-folder-enabled").checked,
    path: $("open-folder-path").value.trim(),
    args: $("open-folder-args").value.trim() || "%1",
  },
  summon: {
    mode,
    enabled: $("summon-enabled").checked,
    key: $("bind-key").textContent.trim() || "Ctrl",
    taps: Number($("tap-count").value) || 2,
    windowMs: Number($("tap-window").value) || 400,
    shortcut: $("shortcut-input").value.trim() || "Ctrl+Shift+Space",
    disableInFullscreen: $("disable-fullscreen").checked,
  },
  rescanMode: $("rescan-mode").value || "auto",
  rescanIntervalMinutes: Number($("rescan-interval").value) || 60,
  ignorePaths: lines($("ignore-paths").value),
  ignoreNames: lines($("ignore-names").value),
  enableTypeFilters: $("enable-filters").checked,
  quickType: {
    enabled: $("quick-enabled").checked,
    allowDesktop: $("quick-desktop").checked,
    blockedPaths: lines($("quick-blocked").value),
  },
});

$("locale").addEventListener("change", () => {
  localePref = $("locale").value;
  setLocale(localePref === "system" ? detectSystemLocale() : localePref);
  refreshI18n();
});

$("btn-bind").addEventListener("click", async (e) => {
  e.preventDefault();
  if (settingsLocked) return;
  if (listening) {
    await setListening(false);
    return;
  }
  await setListening(true);
  window.focus();
});

$("btn-reset-pos").addEventListener("click", async () => {
  if (settingsLocked) return;
  const status = $("save-status");
  try {
    await invoke("reset_palette_position");
    status.textContent = t("reset.ok");
  } catch (err) {
    status.textContent = t("reset.fail", { err: String(err) });
  }
});

$("btn-save").addEventListener("click", async () => {
  if (settingsLocked) return;
  if (listening) await setListening(false);
  const status = $("save-status");
  status.textContent = t("save.saving");
  try {
    const saved = await invoke("save_app_config", { config: readForm() });
    fillForm(saved);
    status.textContent = t("save.ok", { skin: t(`skin.${saved.skin || selectedSkin}`) });
  } catch (err) {
    status.textContent = t("save.fail", { err: String(err) });
  }
});

const refreshIndexStatus = async () => {
  const status = $("index-status");
  try {
    const s = await invoke("index_status");
    const count = Number(s.count || 0).toLocaleString();
    status.textContent = s.scanning
      ? t("index.scanning", { count })
      : t("index.ready", { count });

    if (s.scanning) {
      if (!sawScanning) {
        sawScanning = true;
        lockStartedAt = Date.now();
      }
      const timedOut = Date.now() - lockStartedAt > INDEX_LOCK_TIMEOUT_MS;
      setSettingsLocked(!timedOut);
      $("lock-progress").textContent = t("lock.progress", { count });
    } else if (sawScanning || settingsLocked) {
      setSettingsLocked(false);
      sawScanning = false;
    }
  } catch {
    // ignore
  }
};

$("btn-rebuild").addEventListener("click", async () => {
  if (settingsLocked) return;
  const status = $("index-status");
  status.textContent = t("index.rebuild.requested");
  try {
    await invoke("save_app_config", { config: readForm() });
    await invoke("rebuild_index");
    status.textContent = t("index.rebuild.started");
    sawScanning = true;
    lockStartedAt = Date.now();
    setSettingsLocked(true);
    setTimeout(refreshIndexStatus, 800);
  } catch (err) {
    status.textContent = t("save.fail", { err: String(err) });
  }
});

const showTrayTip = () => {
  $("tray-tip").hidden = false;
};

$("tray-tip-ok").addEventListener("click", async () => {
  try {
    await invoke("ack_tray_tip");
  } catch {
    $("tray-tip").hidden = true;
  }
});

listen("show-tray-tip", () => {
  showTrayTip();
});

listen("config-updated", (ev) => {
  const cfg = ev.payload;
  if (cfg?.skin) {
    selectedSkin = cfg.skin;
    applySkin(selectedSkin, { settings: true });
    renderSkins();
  }
  if (cfg?.locale) {
    localePref = cfg.locale;
    setLocale(localePref === "system" ? detectSystemLocale() : localePref);
    refreshI18n();
  }
});

(async () => {
  try {
    const [cfg, path, resolved] = await Promise.all([
      invoke("get_config"),
      invoke("get_config_path"),
      invoke("resolved_locale").catch(() => detectSystemLocale()),
    ]);
    $("config-path").textContent = path || "(?)";
    setLocale(cfg.locale && cfg.locale !== "system" ? cfg.locale : resolved);
    fillForm(cfg);
    await refreshIndexStatus();
    // Cold start: if already scanning, lock immediately.
    const s = await invoke("index_status").catch(() => null);
    if (s?.scanning) {
      sawScanning = true;
      lockStartedAt = Date.now();
      setSettingsLocked(true);
    }
    setInterval(refreshIndexStatus, 1500);
  } catch (err) {
    setLocale(detectSystemLocale());
    refreshI18n();
    applySkin("midnight", { settings: true });
    renderSkins();
    $("save-status").textContent = t("load.fail", { err: String(err) });
  }
})();
