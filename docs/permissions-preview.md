# Oven 权限与审批预览 · A / B / C

本分支实现[接入方案](mxc-integration.md)的权限、审批和 MXC 离线预览。**请先手动开启 Workspace**。阶段 D 的隐式访问尚未收口，请勿用它运行不可信仓库。启动时沿用 Legacy，模型命令在普通 Agent 模式仍可以直接使用本机。新设置只在当前运行实例中有效，重启时不会从历史记录恢复。

## 本地试用

使用同一版本的 CLI、会话服务和 Desktop。停止旧会话服务后从仓库执行 `cargo run -p oven-cli --offline`。在一个可丢弃的工作区中，用 TUI 或 Desktop 主对话的输入框提交下列命令。涉及文件写入的验证请在没有敏感文件的目录里进行。

| 命令 | 效果 |
| --- | --- |
| `/permissions` | 查看当前等级、Ask、审批设置、沙箱状态、宿主例外和临时 GET 授权 |
| `/permissions workspace` | 启用 Workspace 预览。普通文件可读写，模型 Shell 通过真实 MXC 探测后自动离线运行。再次执行可关闭宿主例外 |
| `/permissions host-once` | 仅在 MXC 探测不可用时，允许主 Agent 逐条申请本机执行。开关持续有效，每条命令都需要重新审批 |
| `/permissions read-only` | 收紧到 Read Only 预览。禁用写型工具、模型进程和外联。本次运行内不能再通过聊天命令升回 Workspace |
| `/permissions never` | 直接拒绝需要审批的操作，保留已经自动允许的操作。此设置不改变 Legacy 的默认执行权限 |
| `/permissions on-request` | 恢复按需审批 |
| `/permissions revoke https://docs.rs` | 撤销该源的 web_fetch 权限。源使用权限摘要中的规范名称 |
| `/permissions revoke` | 清空所有 GET 授权 |
| `/permissions retry` | 清除本轮已拒绝请求的记录。不会自动执行任何操作 |

1. 先启用 Workspace，让模型调用 bash 打印工作目录并写一个普通文本文件。探测成功时目录指向临时副本，命令结束后原工作区出现新文件。用 `/permissions` 查看结果。若返回 `sandbox_unavailable`，仍可使用文件工具。确需本机执行时，启用 host-once 后重新发起调用。选“查看命令”只会产生一张新卡片。核对脚本、解释器、目录和超时后，再选“在本机执行一次”。两张卡都默认拒绝，Y 不能批准本机命令。批准将允许子进程访问宿主文件、凭据和网络。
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

第二条命令要求本机允许启动 MXC 和绑定临时回环监听器。它会对不可用的后端显式报错。常规工作区测试则同时覆盖不可用时的拒绝路径。当前在 macOS ARM64 上实际运行了 Seatbelt 和离线 Rust 夹具。Linux GNU 与 Windows MSVC 的 x64、ARM64 编译路径接入 SDK，仍需逐平台实机验收。Windows 使用无 UI 的 PowerShell，失败时不切换 CMD 或打开容器 UI。Windows GNU、Linux musl 和其他不支持的目标保留文件工具并返回后端不可用。

## 边界与回归入口

| 操作与执行者 | 判定与执行位置 | 自动化验证 |
| --- | --- | --- |
| 主 Agent 的工具发现、执行前检查 | [Selection](../crates/oven-agent/src/core/selection.rs)、[step](../crates/oven-agent/src/runtime/agent/step.rs)、[纯策略](../crates/oven-proto/src/permission.rs) | `policy_is_an_intersection`、`permissions_are_rechecked_after_a_tool_gets_its_execution_slot` |
| JS 内置工具、动态执行器、PTC 的 bash 和创建文件 | [宿主授权](../crates/oven-app/src/capabilities/services.rs)检查声明、实际参数、来源和权限版本。[Workspace](../crates/oven-host/src/workspace.rs)在授权后检查取消状态再执行 | `profile_executor_rechecks_each_actual_command_in_ask_mode`、[PTC 集成测试](../crates/oven-app/tests/ptc.rs)、`permissions_preview_binds_host_consent_to_the_next_command` |
| 文件读写、搜索、PTC 批量编辑 | 受限档使用[统一文件边界](../crates/oven-sandbox/src/files.rs)、[文件工具适配](../crates/oven-host/src/guarded.rs)和 [PTC 写入门禁](../crates/oven-app/src/capabilities/ptc/edits.rs)。用户手动 Shell 走 [run_shell](../crates/oven-app/src/runtime/turn.rs) | [oven-host](../crates/oven-host/src/workspace.rs)、`ask_mode_bang_shell_runs_without_approval`、[假 runner](../crates/oven-agent/src/core/turn.rs) |
| HTTP 与会话授权 | 受限档仅 Workspace 的内置 web_fetch 可申请。由[网络执行器](../crates/oven-host/src/http.rs)限制 HTTPS、443、域名、可用公网 IPv4，逐次解析并固定地址，关闭代理和跳转 | `scope_is_exact_and_transport_is_constrained`、`permissions_web_fetch_can_be_declined_before_dns`、`scoped_grants_recheck_the_queue_and_revoke_in_flight` |
| 子 Agent、MCP、浏览器、扩展、记忆和技能 | 受限档允许[受约束的子 Agent](../crates/oven-app/src/capabilities/subagent.rs)，阻止 External 和未纳管的宿主操作，主 Agent 不加载扩展工具或回调。Legacy 保留原来的独立信任机制 | [权限策略](../crates/oven-proto/src/permission.rs)、[工具适配器](../crates/oven-app/src/runtime/plugins/adapters.rs) |
| 多端会话、后台执行 | [Control](../crates/oven-app/src/runtime/control.rs) 串行处理决策，[Lifecycle](../crates/oven-app/src/runtime/lifecycle.rs) 持有队首，[审批表](../crates/oven-app/src/runtime/permissions.rs)仅在内存中。CLI 单次查询、计划任务和自动唤醒不安装交互通道 | [共享会话与调度](../crates/oven-server/tests/shared.rs)、`permissions_headless_does_not_prompt_or_run_a_host_exception`、`observers_receive_neither_live_nor_replayed_approval_cards` |

### 已知限制

- 一张可见卡和最多 16 个等待项共用 FIFO。队列超限直接拒绝。相同命令的单次批准不能复用。已发出许可的回合在撤销或交接控制权时会保守地取消整轮，已经完成的操作不会回滚。
- 预览的 Ask 禁止直接执行宿主命令。Legacy 的 Ask 仍允许逐条审批，新增两步确认。Full Access 仅保留策略类型，尚无开启入口。
- 保护规则按路径匹配，无法识别普通源码和任意文件里的秘密。手动命令和经两步批准的宿主命令拥有当前用户的本机访问权。
- 受限档停用回合前后的自动 Git 差异统计，避免在文件工具外扫描脏文件。阶段 D 还需覆盖启动时的 MCP 连接与插件激活、其他内部 Git 调用、附件和上下文的隐式访问，以及更完整的 HTTP 策略。请求卡按控制权分发，普通工具记录、历史和诊断仍可能保留原始输入，请勿在命令或 URL 中传递秘密。此版没有验证真实公网的端到端连通性。
