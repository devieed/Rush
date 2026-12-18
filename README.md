# Rush

跨平台快速启动 / 文件搜索工具（Listary 风格）。用 Rust + Tauri 2 编写，本地 SQLite 索引，热键或「随打随搜」即可找到文件、文件夹和应用。

> English: see [README.en.md](./README.en.md)

## 它解决什么问题

Windows 自带的资源管理器「按字母跳转」只能在当前视图里找开头匹配的项，大型目录里几乎不可用；全局搜索又偏慢、结果噪音大。

Rush 提供：

- **全局启动器**：连击 Ctrl（可改）或组合键唤出，即时搜索索引中的文件 / 文件夹 / 应用
- **随打随搜**：在桌面或资源管理器文件夹里直接打字，按当前目录优先筛选，并拦截系统首字母跳转
- **动作页**：结果左键打开；右键进入动作列表（含系统快捷菜单项，带返回）
- **可配置索引**：根目录、忽略规则、重扫策略、开机启动、皮肤与多语言

第二次及以后启动时，Rush **默认驻留系统托盘**，不抢占桌面；首次安装会打开设置页做引导。

## 功能一览

| 能力 | 说明 |
| --- | --- |
| 唤起 | 连击键 / 组合键（互斥）、全屏时可禁用 |
| 搜索前缀 | `/` 命令 · `@` 应用 · `#` 文件夹 · `>` 文件 · `doc:` / `pic:` 等 |
| 随打随搜 | 桌面 + Explorer；面板可贴靠窗口右下角 |
| 索引 | SQLite WAL；目录监听增量；可选 USN（需权限） |
| 外观 | 午夜 / 石墨 / 极光 / 纸白 / 余烬 |
| 语言 | 简体中文、繁體中文、English、Español、Deutsch、日本語、한국어 |

## 环境要求

- Windows 10/11（主要目标平台）+ WebView2
- 开发：Node.js 20+、Rust stable、[Tauri 前置依赖](https://v2.tauri.app/start/prerequisites/)

## 安装使用

### 预编译包

在 [GitHub Releases](../../releases) 下载 NSIS 安装包（`.exe`）或 MSI，安装后从开始菜单或托盘使用。

### 从源码运行（开发）

如需代理：

```powershell
$env:HTTP_PROXY='http://127.0.0.1:9910'
$env:HTTPS_PROXY='http://127.0.0.1:9910'
```

```powershell
npm install
npm run tauri -- dev
```

### 自行编译发布包

```powershell
npm install
npm run tauri -- build
```

产物大致在：

- 可执行文件：`src-tauri/target/release/rush.exe`
- 安装包：`src-tauri/target/release/bundle/nsis/` 与 `bundle/msi/`

打 tag 推送后，GitHub Actions（`.github/workflows/release.yml`）会自动编译并上传到 Release：

```powershell
git tag v0.1.0
git push origin v0.1.0
```

## 使用提示

- 默认 **双击 Ctrl** 唤出（设置里可改次数 / 时间窗；三击建议 ≥ 600ms）
- `Enter` 打开 · `Ctrl+Enter` 所在目录 · `Ctrl+C` 复制路径 · `Esc` 关闭
- 首次启动打开设置；建立索引期间设置会暂时锁定（最长约 120 秒后自动解锁）
- 第一次关闭设置窗口时，会提示「程序继续在托盘运行」
- 配置：`%APPDATA%\rush\Rush\config\config.json`
- 索引库：`%APPDATA%\rush\Rush\data\index.sqlite3`

## 项目结构

```
src/                 启动器 + 设置页前端（Vite）
src/i18n/            多语言文案
src-tauri/           Rust：索引、热键、托盘、Shell 菜单
.github/workflows/   Release 自动构建
```

## 许可

本项目采用 [PolyForm Noncommercial License 1.0.0](./LICENSE)（源码公开，**不是** OSI 意义上的开源协议）：

- **允许**：个人与非商业使用、学习、修改、再分发
- **要求**：保留版权与 `Required Notice` 等署名声明，并附带本协议或协议链接
- **禁止**：商业用途（商用请另行联系授权）

完整条款见仓库根目录 [`LICENSE`](./LICENSE)。
