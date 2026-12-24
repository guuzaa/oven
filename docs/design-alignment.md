# Oven 任务调度台设计与迁移记录

2026-12-24

**Oven 是任务调度台。** 左侧工作区按目录组织会话，中央会话承载任务过程，右侧工作台提供查看和操作任务所需的工具。会话由有序的 Page 组成，每个 Page 是有序的 Block 列表。

| 区域 | 原用词 | 统一用词 | 用户操作 |
| --- | --- | --- | --- |
| 左侧边栏 | 项目、Projects、Sidebar | 工作区 Workspace | 打开目录、切换工作区、查找会话、查看后台状态 |
| 中间 | 对话、聊天、Chat、Conversation | 会话 Session | 提交任务、查看进度、回答问题、审批、继续或分支 |
| 右侧边栏 | 工作区、Workspace、Dock | 工作台 Workbench | 按当前会话切换工具、核对结果、编辑文件 |

左侧工作区负责导航，显示各会话的运行和待答状态。打开多个会话时，每个会话保留各自的工作台标签与焦点。缩窄窗口或最大化工具只改变布局。

## 三栏与内容模型

- [工作区](../crates/desktop/app/src/runtime/workspaces.rs)保存最近目录和会话索引。[左侧导航](../crates/desktop/app/src/desktop/view/sidebar.rs)负责切换、搜索和分组。
- [会话](../crates/desktop/app/src/desktop/session.rs)持有任务状态和草稿。[会话视图](../crates/desktop/app/src/desktop/view/session_view.rs)展示输入、进度、审批和结果。
- [工作台](../crates/desktop/app/src/desktop/workbench.rs)管理工具和标签。[右侧视图](../crates/desktop/app/src/desktop/view/workbench.rs)提供文件、变更、终端、追踪、清单和浏览器等入口。`Dock` 表示具体布局。
- [桌面翻译表](../crates/desktop/ui/src/i18n.rs)与[官网预览](../web/src/components/Preview.astro)使用中、英、日、韩四套文案。左右开关分别对应 `sidebar` 和 `workbench`，文档中 `workspace` 也用于工作区记忆范围。

[Frame::pages()](../crates/desktop/app/src/model/page.rs) 按顺序遍历历史和正在生成的 [Block](../crates/desktop/app/src/model/history.rs)。Page 借用原始 Block，历史与实时内容的分界可以落在同一个 Page 内。分组规则如下。

1. 一次已提交的用户输入构成一个 Page。同一条用户消息的多个 Block 共用该页。未提交的草稿和等待发送的内容留在输入区。
2. 后续回复从第一个响应 Block 开始，直到下一次用户输入。思考、工具调用、追问、对追问的答复和中断标记保留顺序。审批控件本身不创建新页。
3. [编辑器索引](../crates/desktop/editor/src/index.rs)用 `MarkdownIndex` 和 `SourceBlock` 记录 Markdown 源码范围。[渲染分片](../crates/desktop/app/src/desktop/session/activity/slices.rs)用 `RenderSlice` 和 `TableSlice` 处理长内容。折叠、滚动和跨片重复显示表头都不影响逻辑页数。
4. 例如，一次提问后返回长表格和代码，合计两个 Page。复制、导出和分支使用原始消息位置，导出的表头只出现一次。

## 兼容性与验证

| 范围 | 实现与验证 |
| --- | --- |
| 历史会话 | 复用历史消息、`message_index` 和原有传输格式，打开旧会话时构建 Page。无需改写会话文件。[模型测试](../crates/desktop/app/src/model/page.rs)逐一移动实时内容的起点，[视图测试](../crates/desktop/app/src/desktop/gpui_tests/session_view.rs)覆盖长表格的流式更新、回放、折叠和导出。 |
| 桌面设置 | 保留 `desktop-projects.json`、`desktop-pins.json` 和 `desktop-layout.toml`。保留 `last_project`、`last_session` 和 `onboarding = "project"`。[旧布局测试](../crates/desktop/app/src/runtime/tests.rs)验证 `sidebar_open` 仍控制左栏，`chat_width` 表示会话宽度，`workspace_open` 和 `workspace_width` 仍控制右侧工作台。 |
| 快捷键 | [动作 ID 往返测试](../crates/oven-app/src/keybindings.rs)覆盖原有的 12 个动作。`project.open`、`project.reveal`、`project.terminal`、`view.sidebar` 对应工作区，`chat.new`、`chat.model`、`chat.attach`、`chat.rename`、`chat.pin` 对应会话，`view.workspace`、`workspace.next`、`workspace.previous` 对应工作台。默认 Mod+B 切换左栏，Mod+Shift+B 切换右栏。 |
| 多语言 | [桌面场景](../crates/desktop/app/tests/scenarios/language.rs)验证切换语言时新建会话的标题及草稿原文。[官网测试](../web/tests/i18n.test.ts)核对预览和文档的会话、左右栏文案。 |

Cargo workspace、macOS `NSWorkspace`、文件系统工作区根、`MemoryScope::Workspace`、插件存储、`Input::Chat`、Chat Completions、网页和 PageUp / PageDown 保留原有含义。执行任务的编码智能体继续使用 agent 一词。

### 验证结果

- `cargo test --workspace --locked --offline --no-fail-fast` 在独立的提交快照上通过 2,513 项，默认忽略 22 项。桌面主程序通过 378 项。另行运行了流式分片和无窗口绘制基准，以及 macOS 原生浏览器检查。
- Rust 格式检查、涉及的六个 crate 的 Clippy 检查和 10 项 CI 变更检测测试通过。
- 官网 16 项测试通过。Astro 检查无错误或警告，四语构建生成 20 个页面。
- 本次在 macOS 开发构建上验证。未测 Windows、Linux 原生窗口或发布构建。

### macOS 开发构建采样

`cargo bench --locked --offline --profile dev -p oven-desktop --bench render` 在本机原生窗口测得以下布局与绘制耗时。保留已有基准输出名，便于和历史记录比较。

| 场景 | 样本帧 | 中位数 | P95 |
| --- | ---: | ---: | ---: |
| 会话滚动 `chat` | 24 | 4.250 ms | 5.207 ms |
| 流式回复 `stream` | 24 | 7.683 ms | 15.016 ms |
| 长表格 `table` | 24 | 11.375 ms | 15.809 ms |
| 会话搜索 `search` | 27 | 11.912 ms | 16.724 ms |

`cargo test --locked --offline -p oven-desktop --bin oven-desktop measure_streaming_slices -- --ignored --nocapture` 单独测量分片算法。每轮记录 40,000 字节样例的平均追加耗时。改造前只采样一轮，改造后在全仓测试结束后独立运行五轮。

| 分片方式 | 改造前单次均值 | 改造后五轮均值的中位数 | 改造后范围 |
| --- | ---: | ---: | ---: |
| 增量计算 | 5.259 µs | 5.281 µs | 5.247–5.325 µs |
| 全量重算 | 3.248 ms | 3.418 ms | 3.405–3.439 ms |

增量计算的基线在本次五轮取值范围内。全量重算的中位数比基线高约 5.2%。改造前样本有限，无法据此判断差异来自代码还是运行环境。分片计算耗时不包含整帧绘制。

## 历史盘点

<details>
<summary>展开改造前的 29 组同步点与 128 个文件</summary>

以下是基于 `cb4f5d39` 及当时工作树的改造前记录。统计、旧键名、检查项和建议保留原始语境，文件链接已指向迁移后的位置。当前约定及验证见上文。

## 初次盘点的统计口径

| 检查范围 | 同步点 | 去重文件 | 如何处理 |
| --- | ---: | ---: | --- |
| 产品定位与对外文案 | 6 | 17 | 直接同步文案，复核官网预览和模板 |
| 工作区、会话与工作台 | 8 | 46 | 检查交互和术语，内部标识按需重命名 |
| 会话内容与 Page、Block | 5 | 23 | 确定逻辑页边界后再调整模型和渲染 |
| 文档 | 6 | 16 | 10 份产品及技术文档、3 份计划及评测、3 份条件复核 |
| 回归与兼容性验证 | 4 | 26 | 复用现有用例，更新受影响的断言和选择器 |
| **合计** | **29** | **128** | **126 个已跟踪文件和 2 份本地计划** |

按主要职责给每个文件归组一次。清单统计的是需要检查的入口，含联动和回归范围。共享翻译改一处可覆盖多处 UI。未把所有引用 `Chat` 的文件都计为必改，也未把本报告计入总数。

另对 `git ls-files crates/desktop` 中的 175 个 Rust 文件按行检索，含注释和测试。下列为原始命中，各行可重叠，与上表分开计数。去重后共 142 个文件、3,893 行。

| 关键词（Python 正则） | 文件 | 行 |
| --- | ---: | ---: |
| `(?i)project(?!ion\|or\|ed\|ing)\|项目` | 72 | 489 |
| `(?i)workspace\|\bdock\b\|工作区\|工作台` | 47 | 498 |
| `(?i)chat\|conversation\|对话(?!框)\|聊天` | 113 | 2,867 |
| `\b(?:Page\|TablePage\|Block\|BlockKind\|BlockId)\b\|message_pages\|user_pages` | 24 | 199 |

## 改名前的桌面翻译键

[共享翻译表](../crates/desktop/ui/src/i18n.rs) 共筛出 71 个相关键，每个键对应中、英、日、韩四种语言。按主要用途去重。前 55 个优先核对，后 16 个按实际含义处理。部分中文已用“会话”，仍需核对其他语言。终端进程的 `ShellExited` 和已统一的 `ReadOnlySession` 不计入。

| 范围 | 键数 | 现有键 |
| --- | ---: | --- |
| 左侧工作区及引导 | 19 | `GuideIntro`、`ChooseProject`、`DropFolder`、`OrDropFolder`、`MenuRecent`、`MenuExplorer`、`MenuFinder`、`DeleteProject`、`ConfirmProject`、`RecentFailed`、`Open`、`ProjectRequired`、`ProjectActions`、`Projects`、`Search`、`NoMatch`、`Opening`、`NoDirectory`、`UsageScope` |
| 会话及操作 | 29 | `BrowserHint`、`MenuChat`、`RenameChat`、`RenameHint`、`MenuMode`、`ProjectInUse`、`Outline`、`ResizeChat`、`CompactNotes`、`DefaultMode`、`ChatOnly`、`RestoreWindow`、`McpIntro`、`ConfigHint`、`ConfigSaved`、`Conversation`、`New`、`PinChat`、`UnpinChat`、`DeleteChat`、`ConfirmDelete`、`ChatBusy`、`ChatActions`、`LoadingChat`、`NoStore`、`Closed`、`Back`、`TraceTurn`、`Recovering` |
| 右侧工作台 | 7 | `Workspace`、`MaximizeTool`、`RestoreTool`、`ResizeTool`、`BrowserUseHint`、`ShowWorkspace`、`HideWorkspace` |
| 左侧开关，需区分设置侧栏 | 3 | `ShortcutSidebar`、`ShowSidebar`、`HideSidebar` |
| 按目录、记忆、配置或占位符语义复核 | 13 | `NoPlugins`、`NoteStart`、`Memory`、`NoteInstruction`、`NoteFact`、`ConfirmCompact`、`NoteEmpty`、`NoteBusy`、`SkillHint`、`McpProject`、`GitScope`、`Start`、`AskHelp` |

例如，左侧用“打开工作区”“搜索工作区或会话”，中间用“新建会话”，右侧用“展开工作台”。批量删除确认应明确移除该工作区的会话、分支、附件和草稿，并从最近列表移除该目录，保留目录文件与记忆。设置页复用左栏时可继续用“侧栏”。官网 `preview.workspace` 控制右侧工作台，`docs.workspace` 解释工作区记忆范围。

## 改名前的逐项清单

以下路径可直接打开文件。桌面端路径省略 `crates/desktop/`，其中 `desktop/`、`runtime/`、`model/` 和 `ui/input` 位于 `app/src/`。本地未跟踪计划只列文件名。

### 产品定位与对外文案

| 同步点 | 文件 | 检查内容 |
| --- | --- | --- |
| 产品介绍（3） | [app/Cargo.toml](../crates/desktop/app/Cargo.toml)<br>[crates/oven-cli/Cargo.toml](../crates/oven-cli/Cargo.toml)<br>[app/package/ubuntu.sh](../crates/desktop/app/package/ubuntu.sh) | 两份包描述和 Linux 应用菜单、包说明仍把 Oven 定义为 coding agent。建议先介绍任务调度台，再说明编码智能体的作用。 |
| 桌面文案（1） | [ui/src/i18n.rs](../crates/desktop/ui/src/i18n.rs) | 见上方 71 个四语键。包括空状态、菜单、提示、无障碍名称、删除确认、记忆和设置。 |
| 命令行及错误（3） | [crates/oven-cli/src/cli.rs](../crates/oven-cli/src/cli.rs)<br>[crates/oven-agent/src/runtime/agent/request.rs](../crates/oven-agent/src/runtime/agent/request.rs)<br>[crates/oven-app/src/runtime/mod.rs](../crates/oven-app/src/runtime/mod.rs) | `oven desktop` 的帮助及无效目录提示。图像或上下文超限时的 `start a new chat` 也会显示给用户。 |
| 插件面板（2） | [runtime/types/oven.d.ts](../runtime/types/oven.d.ts)<br>[crates/oven-app/src/runtime/plugins.rs](../crates/oven-app/src/runtime/plugins.rs) | 同步 `panel` 注释及 `invalid workspace panel` 报错，保留插件字段与命令行为。 |
| 官网四语（4） | [web/src/i18n/zh.ts](../web/src/i18n/zh.ts)<br>[web/src/i18n/en.ts](../web/src/i18n/en.ts)<br>[web/src/i18n/ja.ts](../web/src/i18n/ja.ts)<br>[web/src/i18n/ko.ts](../web/src/i18n/ko.ts) | 优先看 `home.description/startBody`、`roadmap.desktopBody`、`preview` 的两侧开关与菜单、`docs` 的入门、操作及快捷键。核对共享会话说明是否和当前主控交接一致。 |
| 官网入口（4） | [web/src/components/Preview.astro](../web/src/components/Preview.astro)<br>[web/src/pages/\[...lang\].astro](../web/src/pages/%5B...lang%5D.astro)<br>[web/src/pages/\[...lang\]/docs.astro](../web/src/pages/%5B...lang%5D/docs.astro)<br>[web/src/pages/\[...lang\]/roadmap.astro](../web/src/pages/%5B...lang%5D/roadmap.astro) | 预览里的 `data-project`、`data-chat`、`preview-workspace` 与脚本、样式和 ARIA 成套检查。首页复用简介作元数据。文档快捷键表目前只列左栏，建议补右侧工作台 Mod+Shift+B。 |

### 工作区、会话与工作台

| 同步点 | 文件 | 检查内容 |
| --- | --- | --- |
| 启动与恢复（6） | [main.rs](../crates/desktop/app/src/main.rs)<br>[launch.rs](../crates/desktop/app/src/launch.rs)<br>[runtime/mod.rs](../crates/desktop/app/src/runtime/mod.rs)<br>[runtime/workspaces.rs](../crates/desktop/app/src/runtime/workspaces.rs)<br>[runtime/preferences.rs](../crates/desktop/app/src/runtime/preferences.rs)<br>[desktop/window.rs](../crates/desktop/app/src/desktop/window.rs) | `startup_project`、`ProjectHistory`、`SavedChat` 按根目录组织会话。保留别名路径、最近记录、置顶和窗口恢复。检查 `--window-check` 输出。 |
| 左侧工作区（6） | [desktop/onboarding.rs](../crates/desktop/app/src/desktop/onboarding.rs)<br>[desktop/view/onboarding.rs](../crates/desktop/app/src/desktop/view/onboarding.rs)<br>[desktop/sessions/sidebar.rs](../crates/desktop/app/src/desktop/sessions/sidebar.rs)<br>[desktop/view/sidebar.rs](../crates/desktop/app/src/desktop/view/sidebar.rs)<br>[desktop/view/hover_toggle.rs](../crates/desktop/app/src/desktop/view/hover_toggle.rs)<br>[desktop/view/regions.rs](../crates/desktop/app/src/desktop/view/regions.rs) | `Step::Project`、`ProjectKey`、`project_tree`、`project_folder` 及折叠按钮。核对引导、拖放、最近列表、搜索、空状态和设置侧栏复用。 |
| 会话管理（8） | [desktop/mod.rs](../crates/desktop/app/src/desktop/mod.rs)<br>[desktop/session.rs](../crates/desktop/app/src/desktop/session.rs)<br>[desktop/sessions.rs](../crates/desktop/app/src/desktop/sessions.rs)<br>[desktop/sessions/navigation.rs](../crates/desktop/app/src/desktop/sessions/navigation.rs)<br>[desktop/sessions/actions.rs](../crates/desktop/app/src/desktop/sessions/actions.rs)<br>[desktop/sessions/editor.rs](../crates/desktop/app/src/desktop/sessions/editor.rs)<br>[desktop/sessions/connection.rs](../crates/desktop/app/src/desktop/sessions/connection.rs)<br>[desktop/sessions/notifications.rs](../crates/desktop/app/src/desktop/sessions/notifications.rs) | `Desktop.chats`、`ChatId`、`Target`、`switch_project`。核对切换、分组、后台运行、待答、只读、重连、重命名、置顶和删除。临时窗口内 ID 与已保存会话 ID 分开。 |
| 窗口布局（5） | [desktop/view/mod.rs](../crates/desktop/app/src/desktop/view/mod.rs)<br>[desktop/view/layout.rs](../crates/desktop/app/src/desktop/view/layout.rs)<br>[desktop/view/header.rs](../crates/desktop/app/src/desktop/view/header.rs)<br>[desktop/window/focus.rs](../crates/desktop/app/src/desktop/window/focus.rs)<br>[ui/src/session.rs](../crates/desktop/ui/src/session.rs) | `project_panels`、`workspace()` 和 `chat_workspace()` 涉及主内容区。区分中栏容器、左栏与右侧 Dock，核对窄窗覆盖、最大化、返回焦点和标题栏。 |
| 菜单和键盘（7） | [desktop/commands.rs](../crates/desktop/app/src/desktop/commands.rs)<br>[desktop/commands/app_menu.rs](../crates/desktop/app/src/desktop/commands/app_menu.rs)<br>[desktop/commands/menu.rs](../crates/desktop/app/src/desktop/commands/menu.rs)<br>[desktop/commands/keyboard.rs](../crates/desktop/app/src/desktop/commands/keyboard.rs)<br>[desktop/commands/bindings.rs](../crates/desktop/app/src/desktop/commands/bindings.rs)<br>[desktop/preferences/shortcuts.rs](../crates/desktop/app/src/desktop/preferences/shortcuts.rs)<br>[crates/oven-app/src/keybindings.rs](../crates/oven-app/src/keybindings.rs) | 文件菜单、最近列表、会话菜单、右键菜单、快捷操作、快捷键设置共用动作。`ToggleWorkspace` 现在触发右栏，`Sidebar` 触发左栏。 |
| 设置与范围（4） | [desktop/view/preferences.rs](../crates/desktop/app/src/desktop/view/preferences.rs)<br>[desktop/view/preferences/memory.rs](../crates/desktop/app/src/desktop/view/preferences/memory.rs)<br>[desktop/view/preferences/mcp.rs](../crates/desktop/app/src/desktop/view/preferences/mcp.rs)<br>[desktop/view/usage.rs](../crates/desktop/app/src/desktop/view/usage.rs) | 检查默认模式、字号、恢复、记忆、MCP 来源与用量范围。区分工作区配置和用户全局配置。 |
| 右侧工作台（5） | [desktop/workbench.rs](../crates/desktop/app/src/desktop/workbench.rs)<br>[desktop/view/workbench.rs](../crates/desktop/app/src/desktop/view/workbench.rs)<br>[ui/src/workbench.rs](../crates/desktop/ui/src/workbench.rs)<br>[ui/src/lib.rs](../crates/desktop/ui/src/lib.rs)<br>[desktop/view/workbench/progress.rs](../crates/desktop/app/src/desktop/view/workbench/progress.rs) | `Chat.dock` 保存各会话的标签和焦点。启动器已有文件、变更、终端、追踪、清单和浏览器六个入口，另有补丁、文档、输出和插件标签。`Tool::Tasks` 读取当前会话的待办。 |
| 工具及错误（5） | [desktop/workbench/files.rs](../crates/desktop/app/src/desktop/workbench/files.rs)<br>[desktop/workbench/terminal.rs](../crates/desktop/app/src/desktop/workbench/terminal.rs)<br>[desktop/workbench/browser/controller.rs](../crates/desktop/app/src/desktop/workbench/browser/controller.rs)<br>[desktop/view/workbench/browser.rs](../crates/desktop/app/src/desktop/view/workbench/browser.rs)<br>[desktop/view/transcript/media.rs](../crates/desktop/app/src/desktop/view/transcript/media.rs) | 工具属于工作台，文件和终端仍以工作区为根。核对 `Invalid project path`、`Outside project`、`Chat is not visible` 等硬编码错误和浏览器可见性。 |

### 会话内容与 Page、Block

| 同步点 | 文件 | 检查内容 |
| --- | --- | --- |
| 历史和流式更新（4） | [model/mod.rs](../crates/desktop/app/src/model/mod.rs)<br>[model/history.rs](../crates/desktop/app/src/model/history.rs)<br>[model/live.rs](../crates/desktop/app/src/model/live.rs)<br>[model/projection.rs](../crates/desktop/app/src/model/projection.rs) | 当前由 `Frame.history` 与 `live` 提供行。核对历史加载、流式追加、中断、重试和回放能否得到相同的逻辑页。 |
| 输入与草稿（5） | [ui/input.rs](../crates/desktop/app/src/ui/input.rs)<br>[ui/input/markdown.rs](../crates/desktop/app/src/ui/input/markdown.rs)<br>[ui/input/inline.rs](../crates/desktop/app/src/ui/input/inline.rs)<br>[desktop/view/composer.rs](../crates/desktop/app/src/desktop/view/composer.rs)<br>[desktop/view/composer/inline.rs](../crates/desktop/app/src/desktop/view/composer/inline.rs) | `Field`、`Fragment`、附件槽、引用、撤销、展开输入和排队输入。提交或撤销时避免把临时草稿重复计入会话。 |
| 编辑器索引（4） | [editor/src/index.rs](../crates/desktop/editor/src/index.rs)<br>[editor/src/presentation.rs](../crates/desktop/editor/src/presentation.rs)<br>[editor/src/lib.rs](../crates/desktop/editor/src/lib.rs)<br>[editor/src/block/typing.rs](../crates/desktop/editor/src/block/typing.rs) | `Page.blocks` 有序存放带源码范围和深度的 Markdown 块。父子范围可重叠，`sections()` 另算可编辑分段。 |
| 回复与分页（4） | [desktop/session/activity.rs](../crates/desktop/app/src/desktop/session/activity.rs)<br>[desktop/session/activity/slices.rs](../crates/desktop/app/src/desktop/session/activity/slices.rs)<br>[desktop/view/session_view.rs](../crates/desktop/app/src/desktop/view/session_view.rs)<br>[desktop/view/transcript/user.rs](../crates/desktop/app/src/desktop/view/transcript/user.rs) | `Turn`、`Row`、`Item::Page`、`TablePage` 和长输入预览。建议把显示分片命名为 `RenderSlice`，滚动、切表和折叠均不改变会话页数。 |
| 渲染与操作（6） | [desktop/view/markdown.rs](../crates/desktop/app/src/desktop/view/markdown.rs)<br>[desktop/view/transcript.rs](../crates/desktop/app/src/desktop/view/transcript.rs)<br>[desktop/view/transcript/answers.rs](../crates/desktop/app/src/desktop/view/transcript/answers.rs)<br>[desktop/view/transcript/passage.rs](../crates/desktop/app/src/desktop/view/transcript/passage.rs)<br>[desktop/view/transcript/selection.rs](../crates/desktop/app/src/desktop/view/transcript/selection.rs)<br>[desktop/sessions/branch.rs](../crates/desktop/app/src/desktop/sessions/branch.rs) | 只读块、表格单元格、选区、引用回跳、折叠、复制、导出、编辑和分支需保留源消息定位。`BlockId` 当前由行、分片起点和局部序号构成。 |

### 文档

| 同步点 | 文件 | 检查内容 |
| --- | --- | --- |
| 产品与开发约定（3） | [README.md](../README.md)<br>[CLAUDE.md](../CLAUDE.md)<br>[docs/architectures.md](../docs/architectures.md) | 统一首页定位、三栏职责、Page 层级和 agent 的角色。开发指南里固定 Conversation / Changes / Trace 的描述要对照当前标题栏与工具入口。 |
| 桌面主指南（1） | [docs/desktop.md](../docs/desktop.md) | 重点检查菜单、Right workspace、首次打开、窗口恢复、Trace、记忆、快捷键、Projects、会话操作、源码结构和性能章节。区分逻辑页与分页基准。 |
| 编辑与媒体（2） | [docs/desktop-markdown.md](../docs/desktop-markdown.md)<br>[docs/image-input.md](../docs/image-input.md) | 说明草稿、回复、Markdown 索引、图片引用及长文本分片如何对应 Page 和 Block。 |
| 工作台及入口（4） | [docs/desktop-browser.md](../docs/desktop-browser.md)<br>[docs/plugins.md](../docs/plugins.md)<br>[docs/keybindings.md](../docs/keybindings.md)<br>[docs/oven-cli.md](../docs/oven-cli.md) | 改浏览器所在位置、插件启动器、左右栏操作及 Desktop 启动说明。修改 `Desktop workspace panels` 标题时同步 `desktop.md` 的 `#desktop-workspace-panels` 链接。 |
| 计划及评测（3） | `plan.md`<br>`plugin-roadmap.md`<br>[evals/desktop/README.md](../evals/desktop/README.md) | 根目录前两份为本地未跟踪计划。对齐输入与答案的 Page 约定、切换工作区的插件生命周期。评测文档仅在改选择器时更新。 |
| 条件复核（3） | [docs/v0.4-shared-sessions.md](../docs/v0.4-shared-sessions.md)<br>[docs/session-wire.md](../docs/session-wire.md)<br>[docs/oven-proto.md](../docs/oven-proto.md) | 核对共享会话、历史和消息的边界。保留历史里程碑。只有会话协议或存储发生实质变化时才修订对应格式说明。 |

### 回归与兼容性验证

| 同步点 | 文件 | 检查内容 |
| --- | --- | --- |
| 操作和语言（8） | [desktop/gpui_tests.rs](../crates/desktop/app/src/desktop/gpui_tests.rs)<br>[desktop/gpui_tests/menus.rs](../crates/desktop/app/src/desktop/gpui_tests/menus.rs)<br>[desktop/gpui_tests/sessions.rs](../crates/desktop/app/src/desktop/gpui_tests/sessions.rs)<br>[desktop/gpui_tests/workbench.rs](../crates/desktop/app/src/desktop/gpui_tests/workbench.rs)<br>[app/tests/scenarios/language.rs](../crates/desktop/app/tests/scenarios/language.rs)<br>[app/tests/scenarios/onboarding.rs](../crates/desktop/app/tests/scenarios/onboarding.rs)<br>[app/tests/scenarios/projects.rs](../crates/desktop/app/tests/scenarios/projects.rs)<br>[app/tests/scenarios/settings.rs](../crates/desktop/app/tests/scenarios/settings.rs) | 语言场景直接断言四语新建会话标题。验证菜单、开关、搜索、删除范围和工作台标签隔离，保留用户原文。 |
| 阅读与编辑（8） | [desktop/gpui_tests/session_view.rs](../crates/desktop/app/src/desktop/gpui_tests/session_view.rs)<br>[desktop/gpui_tests/reading.rs](../crates/desktop/app/src/desktop/gpui_tests/reading.rs)<br>[desktop/gpui_tests/inline.rs](../crates/desktop/app/src/desktop/gpui_tests/inline.rs)<br>[ui/input/gpui_tests.rs](../crates/desktop/app/src/ui/input/gpui_tests.rs)<br>[editor/src/tests.rs](../crates/desktop/editor/src/tests.rs)<br>[app/tests/scenarios/branching.rs](../crates/desktop/app/tests/scenarios/branching.rs)<br>[app/tests/scenarios/image_review.rs](../crates/desktop/app/tests/scenarios/image_review.rs)<br>[app/tests/scenarios/stability/streaming.rs](../crates/desktop/app/tests/scenarios/stability/streaming.rs) | 长表格跨片不重复表头，选区复制、引用回跳、图片、导出、编辑分支保持正确。对比流式结束与重开的结构。 |
| 状态及打包（7） | [runtime/tests.rs](../crates/desktop/app/src/runtime/tests.rs)<br>[runtime/tests/conversation.rs](../crates/desktop/app/src/runtime/tests/conversation.rs)<br>[runtime/settings/shortcuts.rs](../crates/desktop/app/src/runtime/settings/shortcuts.rs)<br>[app/tests/common/mod.rs](../crates/desktop/app/tests/common/mod.rs)<br>[app/tests/common/process.rs](../crates/desktop/app/tests/common/process.rs)<br>[app/tests/package/mod.rs](../crates/desktop/app/tests/package/mod.rs)<br>[app/package/ubuntu-check.sh](../crates/desktop/app/package/ubuntu-check.sh) | 用现有配置和最近目录验证启动、窗口恢复、快捷键与打包检查。多处硬编码 `desktop-projects.json` 或启动成功日志。 |
| 性能与网站（3） | [app/benches/render/mod.rs](../crates/desktop/app/benches/render/mod.rs)<br>[app/benches/render/search.rs](../crates/desktop/app/benches/render/search.rs)<br>[web/tests/i18n.test.ts](../web/tests/i18n.test.ts) | 复核长回复增量布局、用户滚动位置、大量会话搜索以及官网四语键一致性。若改首页口号，同步中文 `home.light`、`home.fast` 的精确断言。 |

</details>
