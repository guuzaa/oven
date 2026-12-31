# Oven 快捷键

## 自定义快捷键

打开桌面端的「设置 → 快捷键」，选择「桌面端」或「TUI」。未打开工作区时也能修改。可搜索操作名称、动作 ID、组合键，或点「按键查找」后按下组合。勾选「仅已修改」可以查看覆盖项。

1. 点击行尾的「＋」添加快捷键，或点击已有键位进行修改。在弹窗中按下新组合。使用「×」移除一个键，圆箭头恢复该行默认值。
2. 在弹窗中检查变更预览。可以点「重新录入」换一个组合，或按 Esc 取消。遇到冲突时可取消或替换。两项能互换时也可点「交换」。允许不同作用域使用相同按键，例如紧凑与展开草稿。选区内加粗优先于切换工作区侧栏。
3. 点「保存」。桌面端立即生效。在已运行的 TUI 中输入 `/reload-keys`，也可重启 TUI。可撤销本页上一次保存，或点「全部重置」并确认，恢复当前端的默认值。重置会包含被搜索隐藏的操作。

例如在 macOS 搜索「发送」，点击「发送 · 紧凑输入框」的 Enter，按 ⌘+Enter，点「同时将 Enter 改为换行」，确认后保存。Windows 和 Linux 用 Ctrl+Enter。Shift+Enter 仍可换行。展开草稿、补全、提问和审批保留各自的行为。

页面支持 ↑/↓ 或 Tab、Shift+Tab 移动，Enter 录入当前行的主键，再按 Enter 确认变更。输入法、操作系统和终端可能截获或合并部分按键。若无法录入，换用其他组合。标准编辑、退出保护、弹窗选择、浏览器中断和终端转发等固定操作仍由对应界面处理。

## 保存位置与恢复

用户配置位于 `~/.oven/keybindings.toml`，由[用户目录](../crates/oven-app/src/platform/dirs.rs)确定。首次保存修改才创建文件。Desktop 和 TUI 分区保存，只写与内置默认值不同的动作。工作区配置不会改写快捷键。密钥和会话内容不进入此文件。

每个带引号的动作 ID 对应一组可选组合键。数组整体替换默认键，首项用于提示，空数组表示解绑，删除该项则恢复默认。单次按键可以带修饰键，暂不支持多段序列。桌面端的 `mod` 表示 macOS 的 ⌘ 或其他平台的 Ctrl。TUI 使用实际的 Ctrl、Alt、Shift。逗号和斜杠可写作 `comma`、`slash`。

### 文件格式示例

```toml
version = 1

[desktop]
"chat.new" = ["mod+shift+n"]
"composer.compact.send" = ["mod+enter"]
"composer.compact.newline" = ["enter", "shift+enter"]
"view.usage" = []

[tui]
"mode.next" = ["shift+tab", "f6"]
"image.preview" = ["f7"]
```

点击「重新加载」可重新读取当前端的键表。关闭设置或切换页面会取消未确认的录入。保存使用同目录临时文件、锁内复查和原子替换，保留另一个客户端和未知动作。若外部同时改了同一动作，重新加载后再编辑。详见[保存与备份](../crates/desktop/app/src/runtime/settings/shortcuts.rs)。

无效绑定或冲突会阻止该端加载整组变更。启动时回退到默认值，重载失败时保留正在使用的键表。设置页提供「备份并重置」。确认后在同目录保存 `keybindings-*.toml.bak`。若 TOML 仍可解析，只重置当前端的已知动作。整份 TOML 损坏时两端都会重置。更高版本的文件不会自动覆盖。

## 可配置的动作 ID

沿用已有配置中的动作 ID。`project.*` 对应工作区操作，`chat.*` 对应会话操作。`view.sidebar` 控制左侧边栏，`view.workspace` 控制右侧工作台，`workspace.next` 和 `workspace.previous` 切换工作台标签。

以[共享动作表](../crates/oven-app/src/keybindings.rs)为准。下列 ID 前缀与后缀用点连接。菜单动作 `chat.rename`、`chat.pin` 和 `project.terminal` 默认没有绑定，可以直接添加。

| 客户端 | 前缀 | 后缀 |
| --- | --- | --- |
| Desktop | `app` | `settings`、`search`、`help` |
| Desktop | `project` | `open`、`reveal`、`terminal` |
| Desktop | `chat` | `new`、`model`、`attach`、`rename`、`pin` |
| Desktop | `view` | `sidebar`、`workspace`、`usage` |
| Desktop | `window` | `fullscreen`、`close` |
| Desktop | `editor` | `save` |
| Desktop | `composer.compact` | `send`、`newline` |
| Desktop | `composer.expanded` | `send`、`newline` |
| Desktop | `draft` | `bold`、`italic`、`code`、`strike`、`ordered`、`bullet`、`task` |
| Desktop | `workspace` | `next`、`previous` |
| TUI | `composer` | `send`、`newline` |
| TUI | `mode` | `next` |
| TUI | `image` | `paste`、`preview` |
| TUI | `plugin` | `fill` |

## Desktop 默认键

`Mod` 表示 ⌘（macOS）或 Ctrl（Windows/Linux）。表中列出预期组合，部分手写分支只检查主键或部分修饰键，不把意外匹配当成额外默认绑定。菜单命令仍受工作区、焦点、只读状态和弹窗限制。

按 `commands::install` 的注册次数计，macOS 有 26 条，Windows、Linux 各 23 条，包含作用域不同的同键和重做的备用键。下表还覆盖直接由输入框、面板和弹窗处理的按键。

### 应用与窗口

| 默认键 | 功能 | 条件或区别 |
| --- | --- | --- |
| `Mod+,` | 打开设置 | 可从设置返回 |
| `Mod+O` / `Mod+Shift+R` | 打开文件夹 / 在文件管理器中显示当前工作区 | 显示工作区需要已打开工作区 |
| `Mod+N` / `Mod+W` | 当前工作区新建会话 / 关闭窗口 | 关闭时检查未保存内容 |
| `Mod+F` | 搜索工作区、会话和快捷操作 | 聚焦侧栏搜索框 |
| `Mod+B` / `Mod+Shift+B` | 切换左侧工作区 / 右侧工作台 | 草稿有选区时前者为加粗 |
| `Mod+Shift+U` | 查看用量 | 无工作区也可打开 |
| `Mod+L` / `Mod+Shift+I` | 选择模型 / 添加附件 | 普通草稿可用时 |
| `Ctrl+⌘+F` / `F11` | 切换全屏 | macOS / Windows、Linux |
| `⌘+Shift+/` / `F1` | 打开帮助文档 | macOS / Windows、Linux |
| `⌘+Q` / `⌘+M` | 退出 / 最小化 | 仅 macOS 显式绑定 |
| `Ctrl+Q` | 退出 Oven | Windows 同时请求停止空闲的后台服务，Linux 保留后台服务 |
| `⌘+H` / `Option+⌘+H` | 隐藏 Oven / 隐藏其他应用 | 仅 macOS |
| `F10` | 打开或收起应用菜单 | Windows |

[菜单注册](../crates/desktop/app/src/desktop/commands.rs)还包含无独立默认键的动作，如重命名、置顶、打开外部终端、选择模式、主题、停止、检查更新。工作台启动器的 T 打开内置终端。Esc 根据当前上下文处理，不能直接等同菜单的停止动作。

### 会话、补全与阅读

| 场景 | 默认键与行为 |
| --- | --- |
| 紧凑草稿 | Enter 发送或确认消息编辑，Shift+Enter 换行。已有回合运行时发送会调度后续输入，展开草稿同样适用 |
| 展开草稿 | Mod+Enter 发送或确认编辑，Enter 智能换行，Shift+Enter 普通换行，Esc 收起。MD 源码模式下 Enter 普通换行 |
| 斜杠命令 | ↑/↓ 选候选，Tab 补全当前项或首项，Enter 仅在已有高亮时补全，否则交给草稿，Esc 隐藏 |
| @ 文件 | ↑/↓ 选择，Tab 或 Enter 插入。路径已完整匹配时 Enter 交给草稿。加载中无结果时拦截 Enter，Esc 关闭 |
| 模型、服务商 | ↑/↓ 或 Tab、Shift+Tab 移动，Enter 确认，Esc 关闭或返回。模型搜索有歧义时须明确选择 |
| 模式菜单 | ↑/↓ 选择，Enter 确认，Esc 关闭 |
| 提问、审批、步数上限 | ↑/↓ 选项，Enter 提交选项或非空自由回答，Shift+Enter 在回答框换行。有文字时 ↑/↓ 优先移动光标。审批无默认同意键 |
| 阅读与分页 | 聚焦回复后 Mod+A 全选，Mod+C 复制，Esc 清选区。PageUp/PageDown 滚动会话、文件或补丁面板。有待答请求时滚动问题，按住 Shift 改滚选项 |
| 预览、重命名 | 图片或文本预览用 Esc 关闭。重命名框用 Enter 保存、Esc 取消 |
| Esc 的后续处理 | 先处理当前局部状态，如补全、菜单、选区、搜索、面板。草稿中先收起展开编辑器，再取消消息编辑。没有局部操作时取消正在运行、等待响应的回合或压缩。长按 Enter、Esc 不重复触发会话提交或取消 |

入口见 [键盘分发](../crates/desktop/app/src/desktop/commands/keyboard.rs)、[补全](../crates/desktop/app/src/desktop/session/mentions.rs)、[模型选择](../crates/desktop/app/src/desktop/view/composer/model_picker.rs)、[会话状态](../crates/desktop/app/src/desktop/session.rs)。

### 文本编辑和 Markdown

| 默认键 | 作用 |
| --- | --- |
| Mod+A / Mod+C / Mod+X / Mod+V | 全选、复制、剪切、粘贴。草稿可粘贴图片，密钥框禁用复制、剪切和历史 |
| Mod+Z / Mod+Shift+Z | 撤销 / 重做。Windows、Linux 还支持 Ctrl+Y 重做 |
| ←/→、↑/↓ | 按字符或多行框的视觉行移动。移动时按住 Shift 扩选。附件作为整体移动和删除 |
| Home / End | 当前逻辑行首 / 行尾。macOS 还可用 ⌘+←/→ |
| Mod+Home / End、Mod+↑/↓ | 文本开头 / 结尾 |
| Option+←/→ 或 Ctrl+←/→ | 按词移动，前者用于 macOS，后者用于 Windows、Linux |
| Backspace / Delete | 删除选区或前后字符。macOS 加 Option、其他平台加 Ctrl 按词删除。macOS 加 ⌘ 删至行首或行尾 |
| Mod+B / Mod+I / Mod+E | 草稿有选区时切换粗体、斜体、行内代码 |
| Mod+Shift+X | 富文本选区切换删除线 |
| Mod+Shift+7 / 8 / 9 | 富文本切换有序、无序、任务列表 |
| Tab / Shift+Tab | 富文本列表项及子项缩进 / 反向缩进，补全优先 |
| ↑/↓、Tab / Shift+Tab、Enter、Esc | 标题菜单移动、应用、关闭 |

[输入框](../crates/desktop/app/src/ui/input.rs)和 [Markdown](../crates/desktop/app/src/ui/input/markdown.rs)还处理[结构化输入](../crates/desktop/editor/src/block/typing.rs)。行首输入 `[]`、`[ ]`、`【】`、`- []`、`- 【】` 后按空格转成任务，`》` 转成引用，数字加 `。` 转成编号。内容起点 Backspace 可去掉一层结构。展开富文本中 Enter 延续列表或引用、退出空项，或补齐三反引号代码围栏。这些规则随富文本模式启用。

### 工作台、搜索与设置

| 场景 | 默认键与行为 |
| --- | --- |
| 工作台聚焦 | Ctrl+Tab / Ctrl+Shift+Tab 往后 / 往前切标签，包括 macOS。Esc 先取消放弃修改确认，否则隐藏面板。Trace 选择器可用 Esc 关闭 |
| 启动器聚焦 | ↑/↓、Tab / Shift+Tab 移动，Enter 打开。F 文件、D 变更、T 终端、R 追踪、K 任务、B 浏览器、A 子代理。插件面板无默认字母键 |
| 子代理 | Tab / Shift+Tab 切换可见任务，追问草稿为空时也可用 ↑/↓。追问框沿用紧凑输入框的发送与换行键，默认 Enter 发送或排队、Shift+Enter 换行。主会话有待处理请求时暂停追问 |
| 文件浏览 | ↑/↓、Home / End 移动，Enter 或 → 打开，← 或 Backspace 回上级 |
| 文件编辑、浏览器 | Mod+S 保存文件，Enter 在文件内换行。地址栏 Enter 导航。macOS、Windows 上裸 Esc 可中断当前浏览器控制，网页焦点也有对应监听 |
| 内置终端 | 粘贴动作使用 Mod+V。未被应用动作消费的字符、Ctrl+单字符、Enter、Esc、Tab、空格、退格、删除、方向、Home、End、PageUp、PageDown 由终端编码转发。Ctrl+Tab 系列留给工作台 |
| 侧栏搜索 | ↑/↓ 移动，Enter 打开结果或执行操作，非空搜索默认首项。Shift+F10 打开工作区或会话菜单，Esc 退出搜索 |
| 上下文菜单、Windows 应用菜单 | ↑/↓、Tab / Shift+Tab 移动，Enter 或空格执行，Esc 关闭或退一级。应用菜单另支持 → 进入子菜单、← 返回 |
| 用量 | ←/→、Tab / Shift+Tab 切换时段，有数据时 R 刷新，Esc 关闭 |
| 初次引导 | 欢迎页 Tab / Shift+Tab 移动，Enter 或空格激活，Esc 跳过。语言列表也支持 ↑/↓，Esc 收起。服务商和工作区列表 ↑/↓ 或 Tab 系列移动，Enter 选择。表单 Tab 系列切字段、Enter 验证，Esc 返回 |
| 设置导航 | 有可选项时 ↑/↓、Tab / Shift+Tab 移动，Enter 激活，Esc 收起下拉或返回。服务商配置表单 Tab 系列切字段、Enter 提交 |
| 运行与权限、扩展编辑 | Tab / Shift+Tab 切字段，Mod+S 保存。「运行与权限」的字段聚焦时 Enter 也保存。多行 MCP 参数和 TOML 框 Enter 换行。Esc 退出编辑或返回 |
| 记忆 | 列表 ↑/↓ 移动、Enter 查看。详情 Mod+C 复制、Enter 编辑。编辑时 Tab / Shift+Tab 切换摘要和正文，正文 Enter 换行，Mod+S 保存，Esc 返回 |

参见[工作台](../crates/desktop/app/src/desktop/workbench.rs)、[启动器](../crates/desktop/ui/src/workbench.rs)、[文件浏览](../crates/desktop/app/src/desktop/workbench/files.rs)、[终端](../crates/desktop/app/src/desktop/workbench/terminal.rs)、[浏览器](../crates/desktop/app/src/desktop/workbench/browser/escape.js)、[引导](../crates/desktop/app/src/desktop/onboarding.rs)、[用量](../crates/desktop/app/src/desktop/usage.rs)和[菜单](../crates/desktop/app/src/desktop/commands/app_menu.rs)。

## TUI 默认键

以 [Ui 事件分发](../crates/oven-tui/src/runtime/ui/keys.rs) 为准。图片预览优先消费下一次按键。只读会话单独处理。可写会话中，请求弹窗先于子代理查看器，之后才是普通会话。普通会话会先检查特殊动作、子代理栏和记录滚动，再交给[输入框与弹层](../crates/oven-tui/src/widgets/input.rs)。

| 场景 | 默认键与行为 |
| --- | --- |
| 普通输入 | Enter 提交，忙时通常排队，模型和设置命令特殊处理。Alt+Enter 换行，Shift+Tab（含 BackTab）循环切模式，Ctrl+C 退出。回退历史期间阻止普通 Enter |
| 图片 | 无弹层时 Ctrl+V 从剪贴板添加图片，有附件时 Alt+P 预览光标附近图片。任意按键关闭预览。←/→ 跨过图片，Backspace / Delete 删除 |
| 插件审查 | 有待处理操作、草稿空、无附件且无弹层时 Ctrl+Y 填入命令，Enter 才提交 |
| 记录 | PageUp / PageDown 翻页，已离开底部时 End 恢复跟随。子代理记录也支持 |
| Esc | 无输入弹层时依次考虑撤回最后一条延迟队列输入、退出子代理查看器、取消运行、回退上一条提示。撤回、取消和回退要求 1 秒内连按两次且目标相同。退出查看器一次即可。无其他动作时可收起已结束的子代理栏。空闲且有附件或正在导入时保护草稿 |
| 子代理栏 | 栏可见、草稿空、无弹层时 ↑/↓ 移动，Enter 打开选中的子代理 |
| 子代理查看器 | ↑/↓ 切换，带修饰键的 ↑/↓ 滚一行，x 停止当前子代理，Ctrl+C 退出应用，Esc 按上述规则处理 |
| 只读会话 | ↑/↓ 滚一行，PageUp / PageDown、End 操作记录。q、Esc、Ctrl+C、Ctrl+D 退出。Esc 有子代理查看器时先关查看器 |

### TUI 弹层与问答

| 场景 | 默认键与行为 |
| --- | --- |
| 斜杠命令、@ 文件 | ↑/↓ 选择，Tab 填入，Esc 关闭。Enter 补全未完成项，完整命令执行，完整路径交回输入框 |
| 模型 | 输入过滤、Backspace 删除、↑/↓ 选择、Tab 补全、Enter 进入推理强度选择，↑/↓ 后 Enter 确认。Esc 退一步或关闭 |
| 设置向导 | 输入或 Backspace 编辑，服务商和协议列表 ↑/↓ 选择、Tab 补全。Enter 下一步或提交，Esc 返回或关闭 |
| 审批、循环上限 | ↑/↓ 选择，Enter 确认。Y/y 同意或继续，N/n 或 Esc 拒绝或退出循环，Ctrl+C 取消本轮，PageUp / PageDown 翻正文 |
| 提问 | ↑/↓ 选择，←/→ 横向查看长选项，空格暂停或继续正文自动滚动，PageUp / PageDown 翻正文。Enter 选择或进入自填，Esc 跳过，Ctrl+C 取消本轮 |
| 自填回答 | Enter 提交非空答案，Alt+Enter 换行，Esc 退回选项，Ctrl+C 取消本轮，PageUp / PageDown 仍滚动问题 |

参见 [Esc 决策](../crates/oven-tui/src/core/esc.rs)、[审批](../crates/oven-tui/src/widgets/choice_popup.rs)、[提问](../crates/oven-tui/src/widgets/question_prompt.rs)、[补全](../crates/oven-tui/src/widgets/slash_command_popup.rs)、[文件](../crates/oven-tui/src/widgets/file_mention_popup.rs)、[模型](../crates/oven-tui/src/widgets/model_picker.rs)和[向导](../crates/oven-tui/src/widgets/setup_wizard.rs)。

### TUI 文本编辑

主输入框和自由回答框把剩余按键交给 `Cargo.lock` 中的 `tui-textarea-2 0.12.1`。下表按该版本 `TextArea::input` 核对。移动键加 Shift 扩选，具体组合取决于终端上报的事件。

| 默认键 | 作用 |
| --- | --- |
| ←/→/↑/↓ 或 Ctrl+B/F/P/N | 左、右、上、下移动 |
| Alt+B/F 或 Ctrl+←/→ | 按词后退 / 前进 |
| Alt+[ 或 Alt+P 或 Ctrl+↑，Alt+] 或 Alt+N 或 Ctrl+↓ | 上一段 / 下一段。草稿有图片时 Alt+P 优先预览 |
| Home、Ctrl+A、Ctrl+Alt+B、Ctrl+Alt+← | 行首 |
| End、Ctrl+E、Ctrl+Alt+F、Ctrl+Alt+→ | 行尾。End 优先恢复记录跟随 |
| Alt+<、Ctrl+Alt+P、Ctrl+Alt+↑ | 文本开头 |
| Alt+>、Ctrl+Alt+N、Ctrl+Alt+↓ | 文本结尾 |
| Backspace 或 Ctrl+H，Delete 或 Ctrl+D | 向前 / 向后删除字符 |
| Ctrl+K / Ctrl+J | 删除到行尾 / 行首 |
| Ctrl+W、Alt+H、Alt+Backspace / Alt+D、Alt+Delete | 删除前一个词 / 后一个词 |
| Ctrl+U / Ctrl+R | 撤销 / 重做 |
| Ctrl+X / Ctrl+Y | 剪切 / 粘贴组件内部缓冲区，插件审查填入优先。Ctrl+C 被上层退出或取消占用 |
| Tab、Ctrl+M | 插入缩进、换行。补全优先。若终端把 Ctrl+M 上报为 Enter，按 Enter 的场景处理 |
| Alt+V / Ctrl+V | 编辑区向上 / 向下翻页。普通草稿 Ctrl+V 优先粘贴图片，PageUp / PageDown 由记录或问题正文处理 |

其他入口独立于客户端键表。[CLI 密钥输入](../crates/oven-cli/src/commands/secret.rs)用 Enter 确认、Backspace 删字符、Ctrl+C 中断。[官网文档](../web/src/lib/docs.ts)用 ←/→、Home / End 切换标签，←/→ 切换演示项，Esc 关闭菜单。官网语言和版本选择器也用 Esc 关闭。系统窗口管理器、浏览器页面自身及 shell 的快捷键由各自环境管理。
