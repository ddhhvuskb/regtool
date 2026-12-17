# RegTool — 现代注册表工具 / Modern Registry Tool

[![Windows build](https://github.com/ddhhvuskb/regtool/actions/workflows/windows.yml/badge.svg)](https://github.com/ddhhvuskb/regtool/actions/workflows/windows.yml)
[![Latest release](https://img.shields.io/github/v/release/ddhhvuskb/regtool)](https://github.com/ddhhvuskb/regtool/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

[中文](#中文) · [English](#english)

## 下载 / Download

- **最新版 / Latest release:** https://github.com/ddhhvuskb/regtool/releases/latest
- **直接下载 exe / Direct exe:** https://github.com/ddhhvuskb/regtool/releases/latest/download/regtool.exe
- **全部版本 / All releases:** https://github.com/ddhhvuskb/regtool/releases

单文件 `regtool.exe`，无需安装，Windows 10/11 x64。
Single-file `regtool.exe`, no install needed, Windows 10/11 x64.

## 中文

用 Rust 写的 Windows 注册表编辑器，解决 regedit 搜索慢、无撤销、无备份的痛点。

**招牌功能（v1.2.0）**
- **注册表体检 + 一键优化**：一键扫描打分（0–100），查自启项 / App Paths /
  卸载登记指向已不存在的文件、重复自启；每条带严重度与证据，点一条跳转。
  勾选问题（默认不勾）后一键优化清理：失效自启/重复自启删值、失效 App
  Paths/卸载登记删键、安装目录不存在只清空 InstallLocation 不删登记；
  清理前二次确认列清单、自动备份、写日志可撤销，清理后自动复检刷新分数。
  rundll32、msiexec、未知环境变量等无法确认的目标一律跳过，不误报
- **快照对比**：给任意子树拍快照（JSON 存文档目录，有界采样、截断明说），
  之后与当前状态对比，新增/删除/修改的键和值（旧值 → 新值）逐条列出，
  可导出 Markdown 对比报告
- **强制卸载独立工具**：全部已安装应用可搜索、按名称/大小/安装日期排序，
  痕迹与卸载命令一览，卸载+恢复默认 / 只卸载二选一，残留逐项勾选
- **注册表结构图**：当前子树或五大根键概览的放射布局可视化，节点大小按
  子键+值数量，颜色按根键或最近修改，缩放平移、点击跳转，可导出 SVG/HTML
- **AI 专用模式**：不接任何 AI API、零成本。命令行 `regtool --ai <命令>`
  输出结构化 JSON（search/get/apps/health/optimize/trace/snapshot-diff，写操作默认
  dry-run，`--apply` 才执行且仍走备份+日志）；界面里一键复制当前键/体检/
  应用的结构化上下文给任意 AI。详见 [docs/AI-MODE.md](docs/AI-MODE.md)

**浏览与搜索**
- 五大根键懒加载树（子键缓存、右键菜单）、右侧值表格（行选中、双击编辑、右键菜单）
- 后台线程极速搜索：键名/值名/数据可分别开关、区分大小写、当前子树或全部根键、
  可取消、结果上限可调，搜索时界面不卡
- 地址栏跳转：支持 `HKCU\Software` 别名、斜杠、引号、`Computer\` 前缀，输入时自动补全
- 收藏夹（排序/删除）、最近访问（持久化）、后退/前进/上一级
- 快捷键：Ctrl+F 搜索、Ctrl+L 地址栏、Ctrl+Z 撤销、F5 刷新、F2 重命名、
  Delete 删除选中值、Alt+方向键导航、Esc 清除搜索

**编辑与安全**
- 编辑字符串/可扩展字符串/多字符串/DWORD/QWORD/二进制，输入实时校验
  （DWORD 超范围、二进制奇数位等直接报错，不会悄悄截断）
- 新建/删除/重命名子键与值（键重命名走 RegRenameKey），复制名称/数据/路径
- **默认只读**，手动开编辑模式才能改；每次修改前自动备份 .reg，
  **备份失败则取消写入**；操作日志 + 多步撤销（可撤销到任意一条）
- 危险路径（SYSTEM/SAM/SECURITY/BCD/Winlogon/Policies 等）二次确认
- 导入 .reg 先预览（写入/删除计数、危险路径标红），确认后整单应用、
  一次撤销全部回滚；支持 UTF-16 .reg、删除标记、拖文件到窗口导入
- 导出选中键为 .reg（文档目录）；32/64 位视图切换；一键以管理员身份重启

**变更溯源与强制卸载**
- 「变更溯源」窗口：后台线程扫描（带进度、可取消，界面不卡），注册表本身不记录是谁改的，所以三路证据——本工具操作日志
  （确定）、键最后写入时间（RegQueryInfoKey）时间线、已安装应用清单
  （Uninstall 键）按痕迹键/安装路径/名称/安装日期关联，**每条标注置信度
  （确定/疑似/可能/未知）与证据，推断不冒充事实**
- 点时间线一条变更即定位到键并显示关联应用卡片（发布者/版本/安装日期/
  安装位置/卸载命令）及其注册表痕迹（卸载键、厂商软件键、自启值、App Paths）
- 强制卸载二选一，用户选择：A) 卸载并回到默认配置（把日志中有记录的被改值
  恢复到更改前；无记录则明说无默认可恢复）B) 只卸载不回默认。残留逐项勾选
  才删、二次确认、系统/微软核心组件标红、只读模式禁止、备份失败中止、
  卸载器退出码与每步结果如实报告、日志可撤销（只恢复痕迹，不能重装应用）

**界面与语言**
- 现代 Fluent 风格（圆角、柔和表面、强调色），深浅色跟随系统，状态栏显示
  模式/视图/权限/子键与值数量
- 简体中文 + English，默认跟随系统，设置中可切换；加语言只需往 `lang/` 加 JSON

使用：运行 `regtool.exe`（单文件，v1.2.0）。首次使用建议先只读浏览，
编辑先拿 `HKCU\Software` 下的测试键练手。
构建：`cargo build --release`（Windows）；交叉编译
`cargo build --release --target x86_64-pc-windows-gnu`。
测试：`cargo test`；架构见 [ARCHITECTURE.md](ARCHITECTURE.md)。

## English

A Windows Registry editor written in Rust, fixing regedit's slow search,
no undo, and no backup.

**Signature features (v1.2.0)**
- **Registry Health Check + One-Click Optimization**: one-click scan with
  a 0–100 score — autostart, App Paths and uninstall entries pointing at
  files that no longer exist, plus duplicate autostart targets. Every
  issue carries severity and evidence; click to jump to the key. Check
  the issues you want gone (nothing is checked by default) and optimize:
  broken/duplicate autostart values are deleted, broken App Paths and
  uninstall registrations are removed, a missing install folder only
  clears its InstallLocation value. A confirmation lists every deletion,
  affected keys are backed up first, the batch is journaled and undoable,
  and the check re-runs to refresh the score. Unresolvable targets
  (rundll32, msiexec, unknown env vars) are skipped, never flagged
- **Snapshot Diff**: capture any subtree to JSON in Documents (bounded
  sampling, truncation stated), later diff it against the live registry —
  added/removed/modified keys and values, old → new, exportable as a
  Markdown report
- **Standalone Force Uninstall**: every installed app, searchable and
  sortable by name/size/install date, traces and uninstall command at a
  glance, uninstall+restore-defaults or uninstall-only, leftovers checked
  one by one
- **Structure Map**: radial visualization of the current subtree or all
  five hives; node size by subkey+value count, colour by hive or recent
  modification, pan/zoom, click to jump, export SVG/HTML
- **AI Mode**: no AI API, zero cost. `regtool --ai <command>` prints
  structured JSON (search/get/apps/health/optimize/trace/snapshot-diff; writes are
  dry-run by default, `--apply` executes through backup+journal); the GUI
  copies structured context for the current key / health report / selected
  app to paste into any AI. See [docs/AI-MODE.md](docs/AI-MODE.md)

**Browse & search**
- Lazy tree of the five hives (cached children, context menus) and a value
  grid with row selection, double-click edit and context menus
- Background-thread search over key names / value names / data (each
  toggleable, optional case sensitivity, subtree or all hives, cancellable,
  adjustable result limit) — the UI never blocks
- Address bar with `HKCU\Software` aliases, slashes, quotes, `Computer\`
  prefix and autocomplete while typing
- Favorites (reorder/remove), persistent recent keys, back/forward/up
- Shortcuts: Ctrl+F search, Ctrl+L address bar, Ctrl+Z undo, F5 refresh,
  F2 rename, Delete, Alt+arrows, Esc

**Edit & safety**
- Edit string / expand-string / multi-string / DWORD / QWORD / binary with
  live validation (out-of-range DWORDs and malformed hex are rejected,
  never silently truncated)
- Create/delete/rename keys and values (key rename via RegRenameKey),
  copy name/data/path
- **Read-only by default**; explicit edit mode; auto-backup (.reg) before
  every change and **the write is cancelled if the backup fails**;
  operation journal with multi-step undo (undo back to any entry)
- Dangerous paths (SYSTEM/SAM/SECURITY/BCD/Winlogon/Policies, …) require
  confirmation
- .reg import with preview (write/delete counts, dangerous paths flagged),
  applied as one undoable unit; UTF-16 .reg, delete markers and
  drag-and-drop import supported
- Export the selected key to .reg (Documents folder); 32/64-bit view
  toggle; one-click restart as administrator

**Change trace & force uninstall**
- Change Trace window: the registry never records *who* changed a key, so
  three evidence sources — this tool's journal (certain), key last-write
  times (RegQueryInfoKey) as a timeline, and the installed-app inventory
  (Uninstall keys) correlated by trace keys / install path / name /
  install date. **Every link shows confidence (certain/likely/possible/
  unknown) and its evidence; inference is never dressed up as fact**
- Click a timeline entry to jump to the key and see the linked app card
  (publisher/version/install date/location/uninstall command) plus its
  registry traces (uninstall key, vendor keys, autostart values, App Paths)
- Force uninstall, user's choice: A) uninstall + restore defaults
  (journal-recorded values put back to their pre-change state; no record
  = stated plainly) or B) uninstall only. Leftovers are deleted only when
  individually checked, second confirmation required, system/Microsoft
  core components flagged red, blocked in read-only mode, backup failure
  aborts, exit code and every step reported verbatim, journal undo
  restores traces (it cannot reinstall the app)

**UI & languages**
- Modern Fluent style (rounded corners, soft surfaces, accent color),
  light/dark follows the system, status bar shows mode/view/rights/counts
- Simplified Chinese + English, follows system language, switchable in
  Settings; add a language by dropping a JSON file into `lang/`

Usage: run `regtool.exe` (single file, v1.2.0). Start read-only; practice
editing on a test key under `HKCU\Software` first.
Build: `cargo build --release` (Windows), or cross-compile with
`cargo build --release --target x86_64-pc-windows-gnu`.
Tests: `cargo test`. Architecture: [ARCHITECTURE.md](ARCHITECTURE.md).

MIT License.
