import zhCN from "./locales/zh-CN.js";
import zhTW from "./locales/zh-TW.js";
import en from "./locales/en.js";
import es from "./locales/es.js";
import de from "./locales/de.js";
import ja from "./locales/ja.js";
import ko from "./locales/ko.js";

export const LOCALES = [
  { id: "zh-CN", name: "简体中文" },
  { id: "zh-TW", name: "繁體中文" },
  { id: "en", name: "English" },
  { id: "es", name: "Español" },
  { id: "de", name: "Deutsch" },
  { id: "ja", name: "日本語" },
  { id: "ko", name: "한국어" },
];

const TABLES = {
  "zh-CN": zhCN,
  "zh-TW": zhTW,
  en,
  es,
  de,
  ja,
  ko,
};

let current = "zh-CN";

export const normalizeLocale = (raw) => {
  const s = String(raw || "").trim().replace("_", "-");
  if (!s || s === "system" || s === "auto") return detectSystemLocale();
  if (TABLES[s]) return s;
  const short = s.slice(0, 2).toLowerCase();
  if (s.toLowerCase().startsWith("zh")) {
    if (/tw|hk|mo|hant/i.test(s)) return "zh-TW";
    return "zh-CN";
  }
  const hit = LOCALES.find((l) => l.id.toLowerCase() === s.toLowerCase() || l.id.startsWith(short));
  return hit?.id || "en";
};

export const detectSystemLocale = () => {
  const lang = (typeof navigator !== "undefined" && (navigator.language || navigator.userLanguage)) || "en";
  return normalizeLocale(lang);
};

export const getLocale = () => current;

export const setLocale = (id) => {
  current = normalizeLocale(id);
  return current;
};

export const t = (key, vars = {}) => {
  const table = TABLES[current] || en;
  let text = table[key] ?? en[key] ?? key;
  for (const [k, v] of Object.entries(vars)) {
    text = text.replaceAll(`{${k}}`, String(v));
  }
  return text;
};

/** Apply data-i18n / data-i18n-placeholder / data-i18n-title on a root element. */
export const applyDom = (root = document) => {
  root.querySelectorAll("[data-i18n]").forEach((el) => {
    const key = el.getAttribute("data-i18n");
    if (!key) return;
    el.textContent = t(key);
  });
  root.querySelectorAll("[data-i18n-html]").forEach((el) => {
    const key = el.getAttribute("data-i18n-html");
    if (!key) return;
    el.innerHTML = t(key);
  });
  root.querySelectorAll("[data-i18n-placeholder]").forEach((el) => {
    const key = el.getAttribute("data-i18n-placeholder");
    if (!key) return;
    el.setAttribute("placeholder", t(key));
  });
  root.querySelectorAll("[data-i18n-title]").forEach((el) => {
    const key = el.getAttribute("data-i18n-title");
    if (!key) return;
    el.setAttribute("title", t(key));
  });
};
