# AI Mode / AI 专用模式

RegTool has a headless interface built for AI tools. **No AI API is
called, no key is needed, nothing is sent anywhere** — RegTool only
emits structured JSON that you or your agent can feed to any model.

RegTool 有一个专为 AI 工具设计的无头接口。**不调用任何 AI API、
不需要密钥、不向任何地方发送数据**——只是输出结构化 JSON，
由你或你的智能体喂给任意模型。

## CLI / 命令行

```text
regtool --ai <command> [args] [--apply]
```

Every command prints one JSON document to stdout:
`{"ok": true, "command": "...", ...}` on success,
`{"ok": false, "error": "..."}` on failure. Exit code mirrors `ok`.

每条命令向 stdout 输出一个 JSON 文档：成功为
`{"ok": true, "command": "...", ...}`，失败为
`{"ok": false, "error": "..."}`，退出码与 `ok` 一致。

| Command | Description |
|---|---|
| `search <query> [--root <path>] [--limit N]` | Search key/value names and data / 搜索键名、值名与数据 |
| `get <path>` | Subkeys, values, last-write time of one key / 单个键的子键、值与最后写入时间 |
| `apps` | Installed-app inventory / 已安装应用清单 |
| `health` | Health-check score and issues, each with an executable `fix` / 体检分数与问题清单，每条带可执行 `fix` |
| `optimize` | Cleanup plan for all health issues (dry-run) / 全部体检问题的清理计划（默认 dry-run） |
| `trace [--root <path>]` | Change timeline with app correlation / 变更时间线与应用关联 |
| `snapshot-diff <file.json>` | Diff a saved snapshot against now / 快照与当前状态对比 |
| `set <path> <name> <sz\|expand\|multi\|dword\|qword\|binary> <value>` | Plan a write (dry-run) / 计划写入（默认 dry-run） |
| `delete-value <path> <name>` | Plan a deletion (dry-run) / 计划删除（默认 dry-run） |

Paths accept aliases (`HKCU\Software\...`). Value `data` fields are
display strings (`REG_DWORD 0x0000002a (42)` style in diffs,
plain data in `get`), always paired with their registry `type`.

路径支持别名（`HKCU\Software\...`）。值的 `data` 为展示字符串，
始终与注册表 `type` 成对出现。

## Write safety / 写入安全

`optimize` plans the same cleanup as the GUI's one-click
optimization, for every issue the health check finds: broken or
duplicate autostart values deleted, broken App Paths and uninstall
registrations removed, a missing install folder clearing only its
InstallLocation value. With `--apply` it executes item by item and
reports `done` / `failed` / `skipped` per item plus the backup
files written.

`optimize` 计划与 GUI 一键优化相同的清理，覆盖体检发现的全部问题：
删除失效/重复自启值、删除失效 App Paths 与卸载登记、安装目录不
存在只清空 InstallLocation。加 `--apply` 后逐项执行，报告每项
`done` / `failed` / `skipped` 与备份文件。

Write commands are **dry-run by default**: they return the plan
(current value, planned value, `dangerous` flag) and change
nothing. Only an explicit `--apply` executes, and even then the
write goes through the same service as the GUI: backup `.reg`
before writing (write cancelled if the backup fails) and a journal
entry the GUI can undo. Dangerous paths (SYSTEM, SAM, SECURITY,
Winlogon, Policies, …) refuse even with `--apply` — there is no
headless confirmation, by design.

写命令**默认 dry-run**：只返回计划（当前值、计划值、`dangerous`
标记），不改任何东西。只有显式 `--apply` 才执行，且仍走与 GUI
相同的服务层：写前备份 .reg（备份失败则取消写入）、写入操作日志
（GUI 可撤销）。危险路径（SYSTEM、SAM、SECURITY、Winlogon、
Policies 等）即使加 `--apply` 也拒绝——无头模式没有确认通道，
这是刻意设计。

## GUI copy-for-AI / 图形界面复制给 AI

The **AI Mode** menu in the top bar copies structured context
(JSON plus a ready-made prompt) for the current key, the health
report, or the app selected in Force Uninstall. Paste it into any
AI chat — no account, no API, no cost.

顶栏 **AI 模式** 菜单可把当前键、体检结果或强制卸载中选中应用的
结构化上下文（JSON + 现成提示词）复制到剪贴板，粘贴给任意 AI
即可——无需账号、无需 API、零成本。
