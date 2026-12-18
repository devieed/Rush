# Rush

A fast, Listary-style launcher and file searcher built with Rust and Tauri 2. It keeps a local SQLite index so you can find files, folders, and apps with a hotkey—or by typing directly in Explorer.

> 中文说明见 [README.md](./README.md)

## What problem it solves

Windows Explorer’s built-in “type to jump” only matches the start of names in the current view. In large folders it is weak; the system-wide search is often slow and noisy.

Rush gives you:

- **Global launcher** — multi-tap Ctrl (configurable) or a chord shortcut, then search the index instantly
- **Type-to-search** — type in the desktop or an Explorer folder; Rush scopes to the current directory and swallows the Windows jump-to-file key
- **Actions view** — left-click opens; right-click opens an action page (including shell menu verbs) with a Back button
- **Configurable index** — roots, ignore rules, rescan policy, autostart, skins, and languages

From the second launch onward Rush **stays in the system tray** by default. The first run opens Settings as a short onboarding flow.

## Feature summary

| Area | Details |
| --- | --- |
| Summon | Multi-tap or chord (exclusive); optional fullscreen mute |
| Prefixes | `/` commands · `@` apps · `#` folders · `>` files · `doc:` / `pic:` … |
| Type-to-search | Desktop + Explorer; palette can dock to the window corner |
| Index | SQLite WAL; folder watch; optional USN when permitted |
| Skins | Midnight / Graphite / Aurora / Paper / Ember |
| Languages | zh-CN, zh-TW, en, es, de, ja, ko |

## Requirements

- Windows 10/11 (primary) + WebView2
- Dev: Node.js 20+, Rust stable, [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

## Install & run

### Prebuilt packages

Download the NSIS `.exe` or MSI from [GitHub Releases](../../releases).

### Development

```powershell
# optional proxy
$env:HTTP_PROXY='http://127.0.0.1:9910'
$env:HTTPS_PROXY='http://127.0.0.1:9910'

npm install
npm run tauri -- dev
```

### Build installers yourself

```powershell
npm install
npm run tauri -- build
```

Outputs:

- Binary: `src-tauri/target/release/rush.exe`
- Installers: `src-tauri/target/release/bundle/nsis/` and `bundle/msi/`

Pushing a version tag triggers `.github/workflows/release.yml`, which builds Windows artifacts and attaches them to the GitHub Release:

```powershell
git tag v0.1.0
git push origin v0.1.0
```

## Tips

- Default summon is **double Ctrl** (raise the time window to ≥ 600ms for triple-tap)
- `Enter` open · `Ctrl+Enter` reveal · `Ctrl+C` copy path · `Esc` dismiss
- First launch opens Settings; controls stay locked while the initial index runs (auto-unlock after ~120s max)
- The first time you close Settings, Rush explains that it keeps running in the tray
- Config: `%APPDATA%\rush\Rush\config\config.json`
- Database: `%APPDATA%\rush\Rush\data\index.sqlite3`

## Layout

```
src/                 Launcher + settings UI (Vite)
src/i18n/            UI translations
src-tauri/           Index, hotkeys, tray, shell menu
.github/workflows/   Release automation
```

## License

Rush is licensed under the [PolyForm Noncommercial License 1.0.0](./LICENSE) (source-available; **not** OSI “Open Source”):

- **Allowed:** personal and noncommercial use, study, modification, and redistribution
- **Required:** keep copyright / `Required Notice` attribution and include these terms (or their URL)
- **Not allowed:** commercial use (contact the authors for a commercial license)

Full text: [`LICENSE`](./LICENSE).
