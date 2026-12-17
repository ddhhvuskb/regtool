# Architecture / 大框架

第一步定框架，后续功能只能往既定层里加，不许乱加。宁可慢，不要堆。

## 分层（依赖只能向下）

```
main.rs   入口：窗口 + 系统字体加载；--ai 无头模式在此分流（JSON 输出）
ui/       egui 绘制，按面板拆分；只读 app 状态、调用 app/core 服务
app/      应用状态机：导航、搜索任务、设置、对话框状态
core/     纯逻辑：模型、校验、后端、写服务、日志、搜索、.reg
i18n/     翻译表；界面文字全部走 t(key)，禁止硬编码
lang/     zh-CN.json / en-US.json，加语言只加文件并在 i18n 注册一行
```

依赖方向：`ui → app → core`，`ui/app → i18n`。core 不知道 egui 的存在，
app 不画界面，ui 不含注册表逻辑。

## 模块职责

### core/（全部有单元测试，内存后端驱动）
- `model`：RegPath（解析/别名/危险路径段匹配）、ValueData、名称校验
- `validate`：编辑输入严格校验（DWORD/QWORD 范围、二进制、多字符串），
  错误是 i18n key，core 不产出用户可见句子
- `backend`：`RegistryBackend` trait + 内存实现（测试/演示）
- `backend_windows`：winreg 实现（cfg windows），含 RegRenameKey
- `service`：**所有写操作的唯一入口**——只读守卫、危险确认、
  写前备份（备份失败则禁止写入）、日志、撤销
- `service_import`：.reg 导入应用（同 service 不变量，单独成文件防臃肿）
- `journal`：操作记录 + 多步撤销（undo / undo_to）
- `regfile`：.reg 解析/导出/导入预览，含删除标记、UTF-16 解码
- `search`：递归搜索，可取消、流式回调、结果上限、无权限键不中断
- `elevate`：管理员检测与自提权重启（ShellExecute runas）
- `apps`：已安装应用清单（Uninstall 三处）、痕迹枚举、变更关联
  （置信度+证据，推断不冒充事实；裸厂商键永不作清理目标）。
  关联走 `AppProfile`：每应用只探测一次注册表，之后纯字符串匹配——
  禁止在逐键循环里调用 `app_traces`/`correlate`（v0.3.0 卡死根因）
- `timeline`：变更时间线——本工具日志（确定）+ 键最后写入时间
  （backend `key_last_write`，Windows 走 RegQueryInfoKey）+ 应用关联。
  扫描有界（`TimelineOptions`：键数/事件数/深度）、可取消、报进度；
  前沿不变量 scanned + stack ≤ max_keys
- `uninstall`：强制卸载计划/模式A回默认·B不回/静默参数推导/命令运行器
- `service_uninstall`：卸载执行 prepare/finish 两段（UI 后台线程跑卸载器），
  同 service 不变量：只读守卫、系统核心/危险确认、备份失败中止、日志撤销
- `health`：注册表体检——自启/App Paths/卸载登记失效与重复自启，打分 0–100。
  文件存在性与环境变量注入（纯函数可测）；无法确认的目标（系统启动器、
  PATH 查找、未知 %VAR%）一律跳过，宁可漏报不可误报。问题带原始值名
  （`value_name`），清理不能按展示名删
- `optimize`：一键优化清理计划（纯逻辑）——问题→动作映射（失效/重复自启删值、
  失效 App Paths/卸载登记删键、安装目录不存在只清 InstallLocation）、
  相同动作去重、删键吸收其内清值；`service_optimize` 执行：只读守卫、
  危险确认、受影响键先备份（失败整批中止）、逐项独立执行汇总
  done/failed/skipped、整批一条日志可撤销（删键存整棵子树）
- `snapshot`：子树快照（版本化 JSON）与纯函数 diff（新增/删除/改值/类型
  变化）、Markdown 报告渲染（文案由 UI 注入）。捕获有界（键数/深度/每键
  值数，前沿不变量同 timeline），截断写进快照本身
- `structure`：结构图有界广度采样（截断明说）、放射布局纯函数
  （叶子数分配角度扇区）、自包含 SVG/HTML 导出
- `ai`：AI 专用模式——手写命令解析 + JSON 执行（复用 search/apps/health/
  timeline/snapshot）。写操作默认 dry-run 输出计划，`--apply` 才经
  service 执行（备份+日志），危险路径无头模式直接拒绝。不接任何 AI API

### app/
- `mod`：状态机——当前路径、历史、树缓存、对话框状态、
  PendingWrite（危险确认后重试同一写操作）
- `settings`：持久化设置、收藏、最近访问（字段全带 serde default，
  旧设置文件可继续加载）
- `search_task`：后台线程搜索，独立后端实例，channel 流式回传，可取消
- `trace_state`：溯源窗口与卸载对话框状态；溯源扫描与卸载器都在
  后台线程（独立后端实例），UI 只轮询进度/结果，禁止同步扫注册表
- `features_state`/`tools_state`：体检（含勾选与优化执行、清理后自动复检）/快照与强制卸载/结构图四窗口状态，全部后台线程
  （独立后端实例）+ channel 轮询；AI 上下文（JSON+提示词）拼装

### ui/（单文件不超 ~400 行，超了就拆）
- `mod`：帧入口、快捷键、状态栏、拖放导入
- `theme`：Fluent 风主题（圆角、强调色、深浅对比度）
- `top_bar`：导航、地址栏（自动补全）、编辑开关、搜索框与过滤选项
- `tree`：懒加载树（缓存子键）、右键菜单、收藏/最近管理
- `values`：值表格（行选中/右键菜单）、搜索结果、新建、导出
- `dialogs`：编辑值（实时校验）、重命名、危险/删除确认
- `windows`：操作日志窗口（撤销到此处）、设置窗口
- `import_dialog`：导入预览 → 确认 → 一次撤销单元
- `trace_window`：变更时间线爬到应用卡片（置信度/证据恒显示）
- `uninstall_dialog`：模式A/B、残留逐项勾选、二次确认、逐步报告
- `health_window`：体检分数/严重度计数/问题列表（虚拟化，点击跳转）+
  逐项勾选（默认不勾）/全选全不选/一键优化/二次确认清单/清理结果
- `snapshot_window`：拍快照/选快照/对比结果（虚拟化）/导出报告
- `force_window`：独立强制卸载——应用列表搜索排序 + 痕迹 + 二选一入口
  （与溯源共用同一卸载对话框，不复制流程）
- `map_window`：结构图画布——平移/缩放/悬停统计/点击跳转/导出

## 禁止事项（防屎山）

1. UI/app 禁止直接写后端，写操作必须走 `core::service`。
2. core 禁止出现用户可见文案；错误用 i18n key（`err_*`）。
3. 界面文字禁止硬编码，必须进 `lang/*.json`，中英 key 集合由测试保证一致。
4. 单文件超过约 400 行必须按职责拆分，不许往大文件里继续堆。
5. 不许用 `unwrap`/`expect` 处理可失败的外部输入；错误向上传播并显示。
6. 新功能先想它属于哪一层；跨层调用只允许向下。
7. 备份失败时禁止写入——安全承诺不能打折。
8. 提交前 `cargo test` + 双目标 `cargo clippy` 必须零警告。

## 安全灵魂

默认只读 → 手动开编辑模式 → 每次写前自动备份 .reg（失败则中止）→
操作日志可查 → 多步撤销。危险路径（SYSTEM/SAM/SECURITY/BCD/Winlogon/
Policies 等，段匹配）二次确认。导入先预览、危险项整单中止不部分写入。
