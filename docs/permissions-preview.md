# Oven 权限与升级指南

第一次在桌面或交互终端打开目录时，核对目录后选择运行环境。Oven 按实际目录保存选择。文件内容、历史记录和工具输出仍可能进入模型请求。

- **Native** 仅适用于受信任项目。命令以当前用户身份访问本机文件、凭据和网络，可以启用项目集成。选择时需再次核对目录并确认。
- **Sandbox** 沿用 Workspace 的权限边界，可改写工作区普通文件，命令在离线副本中运行。隔离失败时保留文件工具。
- **受限编辑（Limited）** 可读写项目内的普通文件，关闭联网工具。每次执行命令前都要由你审核，批准后该命令以你的身份在沙箱外运行。Oven 会保留这项选择。沙箱恢复后，可在项目设置中切回沙箱。
- **Read Only** 仅允许模型读取普通工作区文件。禁止模型写入、命令和工具联网。

单次查询、计划任务和子 Agent 不继承 Native。已保存的受限编辑和 Read Only 也约束这些入口。目录授权无法核实时只能只读进入。

### Windows 10 和其他不支持命令沙箱的系统

Oven 使用 MXC 的 ProcessContainer 后端。Windows 10 不具备这一能力，部分 Windows 11 版本也未达到[后端所需的系统版本](https://github.com/microsoft/mxc/blob/main/docs/backends/process-container/os-version-support.md)。已知不支持的系统会直接提供「受限编辑」「只读」「本机」三种选择，无需修复或重启。其他系统由会话服务在后台做实际隔离检查。

已选沙箱的项目仍能用文件工具。项目空闲时，桌面端会在输入框上方提供「受限编辑，命令逐条确认」，策略允许时也可选择「信任此项目并在本机运行」。确认后仅记住这个目录，自动重连当前对话，保留历史、草稿和附件。任何命令都不会自动重放。Ask、Plan 或等待审批时不提供这项快捷切换。

### 在受限编辑中审核命令

核对完整命令、工作目录、解释器和超时，再决定是否「在本机执行一次」。这次授权包括整段脚本和它启动的子进程，可以访问本机文件、凭据和网络。拒绝后可以继续编辑文件。下一次调用仍需审批。拒绝的命令在同一轮中重试会被拦截。

只有当前控制会话的用户可以批准。Ask、Plan、子 Agent、单次查询和无人值守任务不能申请受限编辑的本机执行。命令不可用时，Agent 和 PTC 都不提供 Shell。

在「设置 → 运行与权限 → 默认权限 → 允许申请单次本机执行」中选择「仅受限编辑」即可使用默认的逐条审批。选择「禁止」会关闭申请，选择「含沙箱例外」还允许在沙箱不可用时手动申请。保存后用于新会话。旧版配置若已设置 `allow_host_exception = false`，升级后仍保持「禁止」。可以在设置中修改，或从用户配置删除该行以恢复默认值。项目限制、强制沙箱、只读和拒绝审批的策略仍然有效。

## 更改或撤销目录选择

在 Desktop 的会话输入框下方点击盾牌，选择「更多权限设置 → 项目运行环境」。对话框会在当前会话上方打开，按 Esc 或点击「取消」即可回到草稿。也可以从「设置 → 运行与权限 → 项目运行环境 → 查看或更改」进入。

在终端中，进入目标目录后用 `oven environment show` 查看、`oven environment set` 更改、`oven environment forget` 撤销。

在 Desktop 内更改选择时，当前空闲会话会自动重连。在终端或另一窗口更改后，重新选择该目录或点开原会话即可。打开侧边问答或新建会话复用空白草稿时，Desktop 也会核对目录身份和授权版本。原授权仍有效时沿用连接。选择已变更时，空闲会话按最新选择重新连接，保留未发送的文字和附件。撤销后会再次询问，取消不会清空草稿。即使重新选了同一种环境，旧授权也已失效。

如果原会话仍有任务或排队消息，切回后可以停止任务或撤回消息，不能继续用旧授权发送或批准。待任务结束、队列清空后，再次点开会话。若提示另一窗口或终端仍占用旧会话，先在那里关闭该会话，再重试。可在重新打开的会话中用 `/permissions` 核对最终权限。

## 从旧版本升级

1. 结束进行中的工作，退出旧 CLI 和 Desktop，一起升级两端。会话要求协议 v5，以便服务核对目录运行环境。新版启动时可自动接替明确确认空闲并退出的 0.4.3、0.4.4 服务。Windows 安装程序还会核实服务是否属于目标安装目录，支持停止空闲的 0.4.4 和当前版本服务。升级后重新打开 Oven 可恢复定时调度。旧 JSONL 会话不需要转换。
2. 检查用户的 `~/.oven/config.toml`。原有 `[provider]`、`[providers.*]`、模型选择等继续按兼容规则读取。启动不会改写已有配置、密钥、记忆或插件授权。找不到文件时会创建模板。运行中的进程不会自动重新读取配置。
3. 检查项目 `.oven.toml`。旧的模型地址、提供商、MCP、工具启用列表和运行时自定义不会生效。确认服务地址可信后，只把确需使用的设置移入用户文件。不要照搬不受信任项目的地址或密钥。显式提权、项目脚本和权限表里的未知字段或非法值会报错。项目配置只接受不超过 1 MiB 的普通单链接文件。
4. 在工作区运行 `oven -Q /permissions`。该命令创建独立的非交互实例，Sandbox 会检查命令可用性。已打开会话的有效环境、已存目录选择、用户配置和项目限制请在会话中用 `/permissions` 查看。
5. 使用新会话检查结果。恢复、分支和定时任务按启动配置执行。旧会话里已有的文件内容和工具输出仍可能进入模型上下文。降权不清洗历史，也不会回滚已写入的内容。

若 Desktop 提示协议不兼容，请用同一渠道的新版 CLI 运行 `oven server-status`。旧服务可能只能报告版本，活动情况未知时不能认定为空闲。等任务完成、退出其他客户端后再重试。仍无法切换时，使用对应版本的 `oven stop-server` 安全停服。不支持停服请求的早期版本需先正常退出。切勿删除运行目录或强制结束正在处理任务的进程。

正式版沿用 `~/.oven/run`，调试版改用 `~/.oven/dev`。旧调试版可能仍占用正式版端点，此时可用原调试版或新版正式 CLI 操作。两个渠道共享目录授权、配置和历史，各自运行定时任务。详见[存储说明](storage.md)。

用户配置示例如下。已有权限表时修改原表，避免重复声明。

```toml
[permissions]
# sandbox = "on"
approval = "on-request"
# allow_host_exception = false
allow_full_access = false
```

- `profile = "read_only"` 禁止模型写入、命令和工具联网。无人值守时不能申请额外权限。`approval = "never"` 拒绝一切需要审批的操作，仍允许档位内免审的操作。
- 用户可用 `sandbox = "on"` 把启动上限设为 Sandbox。`sandbox = "off"` 仍需该目录已明确选择 Native。旧的 `profile = "workspace"` 与 `approval = "on_request"` 仍可用。旧配置本身不会授予 Native。
- 项目只能收紧限制。项目中的 `profile = "workspace"`、`profile = "sandbox"` 和 `sandbox = "on"` 将启动上限设为 Sandbox，也可以降至 Read Only、强制 Never、禁止宿主例外、追加禁用工具或模式、关闭子 Agent。对话命令不能放宽这些限制。`legacy` 和 `full_access` 都不是可保存的启动档位。
- 不可用的后端不会自动切换到宿主 Shell。保留安全设置并使用受控文件工具，或切到 Read Only。使用 `oven usage` 和 `oven mem` 可显式管理本机数据。已停用的旧扩展命令不能继续依赖，未注册的斜杠文本可能作为普通消息发给模型。
- 参见[阶段 E 的 Windows 和 Linux 实测](#阶段-e-跨平台验收)。各项结果仅适用于测试时的系统镜像和配置。

## 在 Desktop 中管理权限

点击主对话输入框下方的盾牌按钮，打开「模式与权限」。默认显示「会话模式」「访问范围」「更多权限设置」三项，右侧分别显示当前模式、实际访问范围和审批策略。有临时授权时，菜单会额外显示「临时授权」及数量。菜单支持方向键、Enter 和 Esc，打开菜单不会发送或清空草稿。

- 从「会话模式」选择 Agent 或 PTC。切换模式不会提升权限。
- 从「访问范围」选择「只读」后需要再次确认。本次会话将保持只读。完全访问可以切回「工作区」。切换策略可能中止当前任务、清除已有授权。
- 从「更多权限设置 → 审批策略」选择「按需审批」或「拒绝需审批的操作」。启动时已强制拒绝的会话无法放宽限制。
- 「临时授权」列出已授权的 HTTPS 来源、本机执行申请和完全访问。可以逐项撤销，也可以一次撤销全部。
- 在「更多权限设置」中可查看工作区路径和 MXC 隔离检查结果，或选择「项目运行环境」来更改或撤销此目录的选择。用户配置允许时，还可以在这里打开单次本机执行的申请入口。每条本机命令仍需两次确认。
- 支持的系统若隔离检查失败，文件工具仍可用。修复环境后退出所有客户端、运行 `oven stop-server`，重开 Oven 会重新检查。
- 检查失败后可从提示直接进入「查看权限详情」。在工作区模式下，如果用户策略允许且使用按需审批，等当前任务完成并关闭 Ask 和 Plan 后，选择「允许申请单次本机执行」，再明确要求 Agent 重新提出命令。此操作不会重放失败的命令，也不会开启完全访问。先选「查看本机命令」，核对脚本、目录、解释器和超时，再决定是否「在本机执行一次」。Windows 的工具名是 `bash`，本机解释器是 PowerShell。命令已经启动、超时或返回非零退出码时，Oven 不会自动在本机重试。
- 打开「设置 → 运行与权限 → 默认权限」，选择工作区或只读、默认审批策略以及是否允许两种宿主访问申请，点击「保存」。设置写入 CLI 共用的用户配置，已打开的会话保持原有权限。项目限制仍然优先。
- 需要完全访问时，先在默认权限里启用「允许申请完全访问」并保存。新建会话，保持工作区、Agent 模式和按需审批，空闲时点击盾牌，选择「访问范围 → 完全访问」。核对工作区路径和风险后，在 60 秒内点击「确认开启完全访问」。Esc 取消申请。可以切回工作区或撤销全部临时授权。

权限变更成功后只显示简短回执。开启完全访问或允许申请本机执行后，可直接点击「撤销」切回工作区，或点击「查看权限详情」检查当前会话。回执消失后，仍可通过盾牌菜单撤销。在 CLI 或桌面会话中输入 `/permissions` 可查看完整策略及网站授权列表。

## 临时宿主权限

工作区模式的沙箱例外和完全访问相互独立，默认关闭，均仅在用户配置中允许开启。项目可以禁止这些选项。开启任一选项都不会在启动时授予宿主访问权。启用 Ask 或 Plan 时会撤销工作区的本机执行申请资格，关闭后需要重新申请。宿主命令能使用当前用户的文件、凭据及网络。

- `allow_host_exception = true` 允许在 MXC 不可用时，另行通过 `/permissions host-once` 打开逐条双重确认。
- `allow_full_access = true` 允许当前控制者在空闲的 Workspace、Agent 模式、On Request 下输入 `/permissions full-access`。核对目录与风险提示，60 秒内输入显示的一次性确认命令。主 Agent 随后可直接运行宿主命令，不再逐条审批。旧的宿主例外开关不会开启此能力。
- 用 `/permissions revoke` 或 `/permissions workspace` 立即撤销。控制权变化、断开、清空、切换模式、启用 Ask、Plan 或 Never，以及转为无人值守执行都会撤销 Full Access。目录身份变化时拒绝使用先前授权。子 Agent 仍受 Workspace 或更严权限约束。Full Access 不会恢复插件、自动记忆、MCP 或项目配置覆盖。

## 受限启动的隐式访问

| 入口 | Workspace、受限编辑和 Read Only 的行为 |
| --- | --- |
| MCP、插件、脚本、浏览器工具 | 在注册、连接和发现前关闭。保留内置工具及受控 PTC。插件命令和内置 JS 命令（含 `/usage`、`/loop`）不可用 |
| 自动上下文 | 不自动加载 `AGENTS.md`、`CLAUDE.md`、技能、记忆、Git 环境和差异统计。普通文件仍可通过受控工具按需读取。Desktop 禁用 Git 补丁和项目记忆操作 |
| 文件补全与附件 | `@` 补全使用受控枚举，不解析项目忽略文件。路径附件、剪贴板文件列表、回答内本地图片及编辑器访问使用工作区检查。图片路径必须位于工作区内。远程回答图片不下载。用户粘贴的像素和文本属于显式输入 |
| 历史图片 | 按会话资产目录、固定文件名、长度、摘要和格式读取，允许归档和分支共享已校验的不可变图片。工作区普通读取继续拒绝硬链接 |
| 网页读取 | 只接受 HTTPS 域名和 443 端口。连接前逐跳检查审批、所有 DNS 候选、固定地址和连接对端，禁用系统代理、自动跳转和宿主凭据。混合公网与私网的解析结果整体拒绝。最多十次跳转，网络总预算 30 秒，响应上限 2 MiB。单次批准后即使同源跳转也重新询问 |
| 诊断 | TUI 和 Desktop 显示权限等级、待处理数及当前 HTTPS 授权数。受限启动将完整追踪降为结构化摘要。审批诊断记录调用标识、决策和耗时，省略脚本、查询参数和工具输出。会话历史与诊断文件用途不同 |

## 本地试用

使用同一版本的 CLI、会话服务和 Desktop。停止旧会话服务后从仓库执行 `cargo run -p oven-cli --offline`。在一个可丢弃的工作区中，用 TUI 或 Desktop 主对话的输入框提交下列命令。涉及文件写入的验证请在没有敏感文件的目录里进行。

| 命令 | 效果 |
| --- | --- |
| `/permissions` | 查看当前等级、Ask、审批设置、沙箱状态、宿主例外和临时 GET 授权 |
| `/permissions workspace` | 切换至 Workspace。普通文件可读写，模型 Shell 通过真实 MXC 探测后自动离线运行。再次执行可关闭宿主例外 |
| `/permissions host-once` | 仅在 MXC 探测不可用时，允许主 Agent 逐条申请本机执行。开关持续有效，每条命令都需要重新审批 |
| `/permissions full-access` | 请求临时宿主权限，需先开启对应用户选项并再次确认 |
| `/permissions read-only` | 收紧到 Read Only。禁用写型工具、模型进程和外联。本次运行内不能再通过聊天命令升回 Workspace |
| `/permissions never` | 直接拒绝需要审批的操作，保留已经自动允许的操作。同时关闭临时宿主权限 |
| `/permissions on-request` | 恢复按需审批 |
| `/permissions revoke https://docs.rs` | 撤销该源的 web_fetch 权限。源使用权限摘要中的规范名称 |
| `/permissions revoke` | 清空所有 GET 授权并撤销临时宿主权限 |
| `/permissions retry` | 清除本轮已拒绝请求的记录。不会自动执行任何操作 |

1. 在 Workspace 中，让模型调用 bash 打印工作目录并写一个普通文本文件。探测成功时目录指向临时副本，命令结束后原工作区出现新文件。用 `/permissions` 查看结果。若返回 `sandbox_unavailable`，仍可使用文件工具。确需本机执行且用户配置允许时，启用 host-once 后重新发起调用。选“查看命令”只会产生一张新卡片。核对脚本、解释器、目录和超时后，再选“在本机执行一次”。两张卡都默认拒绝，Y 不能批准本机命令。批准将允许子进程访问宿主文件、凭据和网络。
2. 让模型用 web_fetch 读取一个公开 HTTPS 页面。选“本次”后，下一次调用仍需确认。选“本会话”后，同源不同路径自动通过。换域名、撤销、变更控制端或切换权限后需重新确认。会话权限不能用于 Shell、浏览器或其他工具。
3. 在两个客户端打开同一会话。旁观者收到等待提示，不能响应。第一端退出后，新控制者得到新的请求 ID。全部离开时，尚未获批的请求按无人值守规则处理。
4. 启用 Never 后重新申请本机执行或新的 GET，确认没有审批卡。切到 Read Only 后重试文件修改，确认文件未改变。手动输入的本机命令独立于模型权限，不会给模型授权。

## MXC 离线执行

1. [执行器](../crates/oven-sandbox/src/native.rs)首次在独立临时目录里运行固定脚本，检查读写、嵌套只读、禁读禁写、目录外文件、回环连接与输出。本进程缓存探测结果。环境修复后重启会话服务再试。探测失败时报告原因。实际启动、执行或回写失败都不会转到本机重跑。
2. 每条命令独立建立[临时副本](../crates/oven-sandbox/src/stage.rs)。原工作区加入拒绝列表。直接读写、列目录、搜索、PTC 和副本导入导出共用路径规则。拒绝上级路径、软链接、多个硬链接、Windows 重解析点，排除各层的 `.git`、可识别的 Git 元数据目录、`.oven`、`.oven.toml`、`.env` 及 `.env.*`（含示例）、常用私钥和凭据路径。递归扫描跳过 `target`、`node_modules`、`.venv` 和 `__pycache__`，不依赖仓库的忽略规则。被忽略的普通源码仍可能出现在副本里。
3. 显式拒绝进程网络，使用指定解释器和环境白名单。私有 HOME、临时目录和 Cargo 缓存随本次执行销毁。Unix 可读取已找到的 stable Rust 工具链，不共享用户的依赖缓存。没有依赖时可直接离线构建，需要已有缓存或仓库内依赖的项目可能失败。副本中没有 Git 元数据，无法正常使用 git status。每次复制和校验都会增加延迟，遍历最多 10 万项，输入和输出各限 256 MiB。并发上限 4，标准输出和错误输出各保留前 2 MiB。执行超时从 MXC 启动后计时。
4. 正常退出（含非零退出码）后，仅回写新增或内容改变的普通文件。删除、重命名造成原文件缺失、产生受保护路径或不安全链接、检测到外部修改，均在预检时拒绝回写。空目录与单独的权限变化不回写。发布阶段逐文件再检查身份与内容版本，中途失败会报告已完成数量，已经写入的文件不回滚。取消或超时会终止进程，尚未进入发布的结果丢弃。
5. 子 Agent 的角色工具与父模式允许列表取交集。只读角色始终只读，Read Only 与计划模式只接纳只读角色，Ask 禁止委派。子 Agent 不能递归委派、申请宿主例外或继承网页授权。权限切换会取消进行中和排队的受限任务，追问再次检查父权限。

### 验证

```sh
cargo test --workspace --locked --offline --no-fail-fast
cargo test -p oven-sandbox --locked --offline -- --ignored --nocapture
cargo clippy --workspace --tests --locked --offline -- -D warnings
```

第二条命令要求本机允许启动 MXC 和绑定临时回环监听器。它会对不可用的后端显式报错。macOS ARM64 已在开发机验证 Seatbelt 和离线 Rust 夹具。Windows GNU、Linux musl 和其他不支持的目标保留文件工具并返回后端不可用。

### 阶段 E 跨平台验收

[首轮](https://github.com/guuzaa/oven/actions/runs/52315034904)覆盖默认权限、旧配置和 Desktop 权限管理。[复测](https://github.com/guuzaa/oven/actions/runs/52315903364)使用提交 `ff3eda14`。主 Agent 和子 Agent 均从没有权限表的工作区直接启动，不预先发送权限切换命令。主 Agent 的命令启动后先写入标记，只有普通文件可见且敏感文件不可见时才写入成功结果。环境不支持隔离执行时，测试要求该标记文件不存在。

| 运行环境 | 工作区命令 | Desktop 权限与输入框回归 |
| --- | --- | --- |
| Ubuntu 22.04 x64 | [默认配置通过真实隔离](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797968243)，覆盖子进程清理、离线构建和 PTC 批量编辑 | [20 项通过](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797968924) |
| Ubuntu 24.04 x64 | [系统限制导致启动前拒绝](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797969009)，未验证进程内隔离 | [20 项通过](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797969126) |
| Windows Server 2025 x64 | [系统能力不可用，启动前拒绝](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797968718)，未验证进程内隔离 | [23 项通过](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797968925) |
| Windows 11 ARM64 | [默认拒绝，显式启用兼容选项后通过真实隔离](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797968766)，两种配置分别验证首次命令、子 Agent 和单次审批 | [23 项通过](https://github.com/guuzaa/oven/actions/runs/52315903364/job/161797969143) |

四个环境均通过配置迁移、权限上限、完全访问二次确认与撤销、共享会话和无人值守调度检查。无法启动时保留文件工具，不自动转为本机执行。在无法启动的环境中，另行启用单次本机执行申请，验证二次确认及票据不可复用。测试未放宽系统安全设置。

Desktop 使用 GPUI 测试窗口和临时配置，覆盖模式与权限菜单、只读限制、完全访问确认与取消、控制权变更、逐项和全部撤销、配置保存冲突、四种界面语言的窄窗口布局、模型与思考强度的间距和独立点击。统计采用外层测试汇总，子进程重复打印的测试不重复计数。未启动安装包进行人工验收。

### 阶段 D 跨平台验收

[阶段 D 工作流](https://github.com/guuzaa/oven/blob/99cd79f8/.github/workflows/mxc-stage-d.yml)分别记录原生探测、隔离测试和应用层回归。只有原生测试实际执行并通过，才能确认该配置下的进程隔离。已知不兼容的环境必须拒绝执行，不能退回宿主 Shell。

[首轮](https://github.com/guuzaa/oven/actions/runs/52302239122)在四个镜像上验证了项目配置降权、MCP 和插件启动限制、隐式上下文、图片和补全、HTTP 授权、CLI 单次查询、审批可见性、共享会话及定时任务。HTTP 测试使用可控 DNS 候选和本地回环服务，未连接公网。模型返回由夹具生成，文件工具和可用的 MXC 后端实际执行。

子 Agent 测试覆盖从 `.oven.toml` 受限启动和进入会话后切换权限两条路径。命令只能在看不到 `.env` 和 `.oven.toml` 时写出验证文件。应用层的探测结果必须与独立探测一致。后端不可用时，测试要求验证文件不存在。两种情况下都要检查普通文件写入、敏感文件保护及收紧至只读后的追问限制。

[复测](https://github.com/guuzaa/oven/actions/runs/52304141742)使用提交 `99cd79f8`。各镜像的结果如下。

| 运行环境与日志 | 原生进程隔离 | 应用层结果 |
| --- | --- | --- |
| [Ubuntu 22.04 x64](https://github.com/guuzaa/oven/actions/runs/52304141742/job/161758114016) | 通过，Bubblewrap 0.6.1 | 子 Agent 离线执行并回写验证文件。PTC 拒绝冲突提案，随后完成 100 个文件的批量编辑与验证 |
| [Ubuntu 24.04 x64](https://github.com/guuzaa/oven/actions/runs/52304141742/job/161758114128) | 无法启动，Bubblewrap 0.9.0 配置回环接口被拒绝 | 子 Agent 未执行命令，受控文件工具仍可用 |
| [Windows Server 2025 x64](https://github.com/guuzaa/oven/actions/runs/52304141742/job/161758113977) | 无法启动，PSEC 未启用 | 子 Agent 未执行命令，受控文件工具仍可用 |
| [Windows 11 ARM64](https://github.com/guuzaa/oven/actions/runs/52304141742/job/161758113346) | 默认配置下 PowerShell 初始化失败。显式启用容器 UI 后通过 | 分别启动测试进程验证默认拒绝和启用后的隔离执行。未自动切换配置 |

首轮发现 PTC 测试在不支持的平台上会直接成功退出。复测只在通过 MXC 探测的 Linux 镜像运行该项，并检查受限批量测试完成后输出的 `MXC_PTC_BATCH_VERIFIED`。当时的版本 `99cd79f8` 尚不支持 Windows PTC。现行 Windows 策略见 [PTC 隔离与用户授权](ptc-mode.md#ptc-isolation)。测试未放宽宿主机安全设置。

### 阶段 C 跨平台验收

**排查 Bash 无法启动。** 在桌面打开权限菜单的详情，或在终端输入 `/permissions`。当检查失败时，Oven 会区分 Windows 缺少 PSEC 能力、PowerShell 初始化失败、Bubblewrap 回环配置失败、本地监听失败和系统权限拒绝等情况。检查失败的命令不会启动。若系统不支持所需的隔离能力，例如 Windows 10，可为当前项目选择「受限编辑」。策略允许时，每条本机命令都需单独确认。修复系统环境后可以再切回沙箱。

如果提示 PowerShell 初始化失败（`0xC0000142`），且愿意为容器启用 UI，请先完全退出 Oven，再从设置了下文环境变量的 PowerShell 启动。客户端仅向新建的会话服务传递值为 `1` 的显式选择。已有的服务进程不会重新读取环境变量。这项设置不能补齐 Windows 缺失的 PSEC 能力。若系统拒绝在回环端口监听，请检查运行 Oven 服务的进程是否获准创建本地套接字。隔离检查不会跳过网络验证。

[工作流](https://github.com/guuzaa/oven/blob/ce55200e/.github/workflows/mxc-stage-c.yml)在功能分支运行真实探测。[本轮验收](https://github.com/guuzaa/oven/actions/runs/52297830483)使用提交 `ce55200e`。默认配置通过探测后，CI 才对该配置执行进程隔离用例。对已知不兼容的镜像，CI 明确标记 `MXC_UNAVAILABLE`，并验证命令被拒绝、工作区没有产生执行标记。未知错误、隔离失败或文件工具失败都会使任务失败。Windows 11 单独验证显式开启容器 UI 的配置。

| Actions 运行环境 | 进程结果 | 说明 |
| --- | --- | --- |
| Ubuntu 22.04 x64，Bubblewrap 0.6.1 | [通过](https://github.com/guuzaa/oven/actions/runs/52297830483/job/161736950418) | Bash、离线 Cargo、工作区读写、回环阻断、超时和后代回收。私有临时目录内写入同名文件时，额外核验宿主文件未变、新沙箱不可见 |
| Ubuntu 24.04 x64，Bubblewrap 0.9.0 | [无法启动](https://github.com/guuzaa/oven/actions/runs/52297830483/job/161736950894) | 建立回环接口时 `RTM_NEWADDR` 被拒绝。保留宿主安全设置 |
| Windows Server 2025 x64，构建 26100 | [无法启动](https://github.com/guuzaa/oven/actions/runs/52297830483/job/161736950808) | SDK 报告 PSEC 未启用 |
| Windows 11 ARM64，构建 26200，默认禁用 UI | [无法启动](https://github.com/guuzaa/oven/actions/runs/52297830483/job/161736950704) | Windows PowerShell 初始化失败，退出码 `0xC0000142` |
| Windows 11 ARM64，构建 26200，启用容器 UI | [通过](https://github.com/guuzaa/oven/actions/runs/52297830483/job/161736950704) | PowerShell、受保护路径、子进程读取边界、回环阻断、取消后代进程 |

四个任务都通过了受限文件读写、活动锁排除、子 Agent 权限继承和追问、只读角色及无人值守测试。Ubuntu 22.04 和显式启用容器 UI 的 Windows 11 ARM64 验证了子 Agent 可在沙箱内执行命令且看不到工作区的 `.env`。Ubuntu 24.04 和 Windows Server 2025 验证了子 Agent 无法启动命令，无人值守时也不会批准宿主执行。

**Windows 容器 UI 需显式选择。** 在启动 Oven 会话服务的 PowerShell 中设置 `$env:OVEN_MXC_WINDOWS_CONTAINER_UI = "1"`。该设置允许使用 ProcessContainer 隔离桌面上的 UI 功能，保留禁用剪贴板、输入注入和网络的策略。它对该服务进程中的会话生效。通过 `/permissions` 查看状态。清除变量并重启服务即可恢复默认值。Oven 不会自动切换配置、改用 CMD 或继承宿主用户环境。`LOCALAPPDATA` 和 `APPDATA` 均指向单次执行的私有目录。

**修复记录。** [首轮](https://github.com/guuzaa/oven/actions/runs/52291535909)暴露了 Linux 临时目录误判、Windows 环境缺项和覆盖已有文件时的访问错误。Windows 现在会在最终身份校验后释放目标文件句柄，保留父目录句柄直至替换结束。[第二轮](https://github.com/guuzaa/oven/actions/runs/52292251185)中 Windows 网络探测超时，已改用有界连接等待，宿主继续检查监听器。[第三轮](https://github.com/guuzaa/oven/actions/runs/52293021784)发现 Windows 子进程正向对照失败，补全固定系统路径变量，并在测试里显式传入工作目录、核验退出码。只有子进程读到普通文件后，才会检查它能否读到宿主文件。

[应用层复测](https://github.com/guuzaa/oven/actions/runs/52293841185/job/161723682461)发现，.NET 可以写入文件时，PowerShell 的 `Set-Content`、`Test-Path` 仍可能失败。[显式切换目录](https://github.com/guuzaa/oven/actions/runs/52295088067/job/161727852467)也会超时。[七组对照](https://github.com/guuzaa/oven/actions/runs/52295876717/job/161730431210)中，显式导入系统自带的 `Microsoft.PowerShell.Management` 模块可以完成文件命令和子进程读取。Windows PowerShell 5.1 适配器采用该方式，探测时也使用真实文件命令。命令按 PowerShell 片段执行，前置模块导入会增加冷启动开销。其他模块和要求位于脚本第一行的语法尚未验收。

[Windows 应用层日志](https://github.com/guuzaa/oven/actions/runs/52296533101/job/161732617485)还揭示了工作区内运行记录的文件锁冲突。受限文件工具和临时副本会在打开文件前排除 `.prune.lock`，以及文件名由 12 位十六进制运行 ID 和 `.jsonl`、`.pending` 或 `.lock` 构成的文件。此规则也会隐藏其他同名项目文件。普通 `Cargo.lock` 仍可使用。

以上只覆盖对应运行镜像和 SDK 1.3.0。回环测试没有访问公网。这些测试也没有验证窗口、桌面和剪贴板隔离的全部行为。

## 边界与回归入口

| 操作与执行者 | 判定与执行位置 | 自动化验证 |
| --- | --- | --- |
| 主 Agent 的工具发现、执行前检查 | [Selection](../crates/oven-agent/src/core/selection.rs)、[step](../crates/oven-agent/src/runtime/agent/step.rs)、[纯策略](../crates/oven-proto/src/permission.rs) | `policy_is_an_intersection`、`permissions_are_rechecked_after_a_tool_gets_its_execution_slot` |
| JS 内置工具、动态执行器、PTC 的 bash 和创建文件 | [宿主授权](../crates/oven-app/src/capabilities/services.rs)检查声明、实际参数、来源和权限版本。[Workspace](../crates/oven-host/src/workspace.rs)在授权后检查取消状态再执行 | `profile_executor_rechecks_each_actual_command_in_ask_mode`、[PTC 集成测试](../crates/oven-app/tests/ptc.rs)、`permissions_preview_binds_host_consent_to_the_next_command` |
| 文件读写、搜索、PTC 批量编辑 | 受限档使用[统一文件边界](../crates/oven-sandbox/src/files.rs)、[文件工具适配](../crates/oven-host/src/guarded.rs)和 [PTC 写入门禁](../crates/oven-app/src/capabilities/ptc/edits.rs)。用户手动 Shell 走 [run_shell](../crates/oven-app/src/runtime/turn.rs) | [oven-host](../crates/oven-host/src/workspace.rs)、`ask_mode_bang_shell_runs_without_approval`、[假 runner](../crates/oven-agent/src/core/turn.rs) |
| HTTP 与会话授权 | 受限档仅 Workspace 的内置 web_fetch 可申请。由[网络执行器](../crates/oven-host/src/http.rs)限制 HTTPS、443、域名、可用公网 IPv4 或 IPv6，逐跳重新授权、解析并固定地址，关闭代理 | `scope_is_exact_and_transport_is_constrained`、`permissions_web_fetch_can_be_declined_before_dns`、`scoped_grants_recheck_the_queue_and_revoke_in_flight` |
| 子 Agent、MCP、浏览器、扩展、记忆和技能 | 受限档允许[受约束的子 Agent](../crates/oven-app/src/capabilities/subagent.rs)，阻止 External 和未纳管的宿主操作，主 Agent 不加载扩展工具或回调 | [权限策略](../crates/oven-proto/src/permission.rs)、[工具适配器](../crates/oven-app/src/runtime/plugins/adapters.rs) |
| 多端会话、后台执行 | [Control](../crates/oven-app/src/runtime/control.rs) 串行处理决策，[Lifecycle](../crates/oven-app/src/runtime/lifecycle.rs) 持有队首，[审批表](../crates/oven-app/src/runtime/permissions.rs)仅在内存中。CLI 单次查询、计划任务和自动唤醒不安装交互通道 | [共享会话与调度](../crates/oven-server/tests/shared.rs)、`permissions_headless_does_not_prompt_or_run_a_host_exception`、`observers_receive_neither_live_nor_replayed_approval_cards` |

### 已知限制

- 一张可见卡和最多 16 个等待项共用 FIFO。队列超限直接拒绝。相同命令的单次批准不能复用。已发出许可的回合在撤销或交接控制权时会保守地取消整轮，已经完成的操作不会回滚。
- Ask 隐藏写入工具并禁止委派。每条模型命令按实际参数单独审批，批准后仍可能修改文件。Native 使用本机权限，Sandbox 必须通过隔离探测且不能回退到宿主。无人审阅、审批设为 Never 或处于 Read Only 时，Ask 下的命令不会执行。受限进程网络和自定义排除路径暂不支持配置。
- 保护规则按路径匹配，无法识别普通源码和任意文件里的秘密。手动命令和经两步批准的宿主命令拥有当前用户的本机访问权。
- 以上限制面向 Agent 及其隐式输入。用户显式运行的本机命令、手动启动的外部应用、用户配置的模型服务和 Oven 自身维护通信使用独立的信任边界。不要在脚本或 URL 中附带秘密，原始输入和工具输出可能进入普通会话记录及模型请求。
- 跨平台结果只覆盖对应提交、运行镜像和配置。阶段 D 未做公网端到端验收及 Desktop 原生窗口自动化测试。
