# Oven 权限与审批预览 · A / B

本分支实现[接入方案](mxc-integration.md)的前两阶段。**尚未接入 MXC**。这版用于验证工具权限、审批顺序和控制权，不能用来运行不可信仓库。启动时沿用 Legacy，模型命令在普通 Agent 模式仍可以直接使用本机。新设置只在当前运行实例中有效，重启时不会从历史记录恢复。

## 本地试用

使用同一版本的 CLI、会话服务和 Desktop。停止旧会话服务后从仓库执行 `cargo run -p oven-cli --offline`。在一个可丢弃的工作区中，用 TUI 或 Desktop 主对话的输入框提交下列命令。涉及文件写入的验证请在没有敏感文件的目录里进行。

| 命令 | 效果 |
| --- | --- |
| `/permissions` | 查看当前等级、Ask、审批设置、沙箱状态、宿主例外和临时 GET 授权 |
| `/permissions workspace` | 启用 Workspace 预览。保留现有文件读写，禁用模型 Shell。再次执行可关闭宿主例外 |
| `/permissions host-once` | 在 Workspace 中允许模型逐条申请本机执行。这个开关持续有效，每条命令都需要重新审批 |
| `/permissions read-only` | 收紧到 Read Only 预览。禁用写型工具、模型进程和外联。本次运行内不能再通过聊天命令升回 Workspace |
| `/permissions never` | 直接拒绝需要审批的操作，保留已经自动允许的操作。此设置不改变 Legacy 的默认执行权限 |
| `/permissions on-request` | 恢复按需审批 |
| `/permissions revoke https://docs.rs` | 撤销该源的 web_fetch 权限。源使用权限摘要中的规范名称 |
| `/permissions revoke` | 清空所有 GET 授权 |
| `/permissions retry` | 清除本轮已拒绝请求的记录。不会自动执行任何操作 |

1. 先启用 Workspace，让模型调用 bash 打印工作目录。此时没有可用的沙箱，不能执行。再启用 host-once，重新发起调用。选“查看命令”只会产生一张新卡片。核对脚本、解释器、目录和超时后，再选“在本机执行一次”。两张卡都默认拒绝，Y 不能批准本机命令。批准将允许子进程访问宿主文件、凭据和网络。
2. 让模型用 web_fetch 读取一个公开 HTTPS 页面。选“本次”后，下一次调用仍需确认。选“本会话”后，同源不同路径自动通过。换域名、撤销、变更控制端或切换权限后需重新确认。会话权限不能用于 Shell、浏览器或其他工具。
3. 在两个客户端打开同一会话。旁观者收到等待提示，不能响应。第一端退出后，新控制者得到新的请求 ID。全部离开时，尚未获批的请求按无人值守规则处理。
4. 启用 Never 后重新申请本机执行或新的 GET，确认没有审批卡。切到 Read Only 后重试文件修改，确认文件未改变。手动输入的本机命令独立于模型权限，不会给模型授权。

## 边界与回归入口

| 操作与执行者 | 判定与执行位置 | 自动化验证 |
| --- | --- | --- |
| 主 Agent 的工具发现、执行前检查 | [Selection](../crates/oven-agent/src/core/selection.rs)、[step](../crates/oven-agent/src/runtime/agent/step.rs)、[纯策略](../crates/oven-proto/src/permission.rs) | `policy_is_an_intersection`、`permissions_are_rechecked_after_a_tool_gets_its_execution_slot` |
| JS 内置工具、动态执行器、PTC 的 bash 和创建文件 | [宿主授权](../crates/oven-app/src/capabilities/services.rs)检查声明、实际参数、来源和权限版本。[Workspace](../crates/oven-host/src/workspace.rs)在授权后检查取消状态再执行 | `profile_executor_rechecks_each_actual_command_in_ask_mode`、[PTC 集成测试](../crates/oven-app/tests/ptc.rs)、`permissions_preview_binds_host_consent_to_the_next_command` |
| 文件读写、搜索、PTC 批量编辑 | 复用已有工作区路径检查和 [PTC 写入门禁](../crates/oven-app/src/capabilities/ptc/edits.rs)。用户手动 Shell 走 [run_shell](../crates/oven-app/src/runtime/turn.rs) | [oven-host](../crates/oven-host/src/workspace.rs)、`ask_mode_bang_shell_runs_without_approval`、[假 runner](../crates/oven-agent/src/core/turn.rs) |
| HTTP 与会话授权 | 受限档仅 Workspace 的内置 web_fetch 可申请。由[网络执行器](../crates/oven-host/src/http.rs)限制 HTTPS、443、域名、可用公网 IPv4，逐次解析并固定地址，关闭代理和跳转 | `scope_is_exact_and_transport_is_constrained`、`permissions_web_fetch_can_be_declined_before_dns`、`scoped_grants_recheck_the_queue_and_revoke_in_flight` |
| 子 Agent、MCP、浏览器、扩展、记忆和技能 | 受限档阻止 External 和未纳管的宿主操作，取消已有子任务，主 Agent 不加载扩展工具或回调。Legacy 保留原来的独立信任机制 | [权限策略](../crates/oven-proto/src/permission.rs)、[工具适配器](../crates/oven-app/src/runtime/plugins/adapters.rs) |
| 多端会话、后台执行 | [Control](../crates/oven-app/src/runtime/control.rs) 串行处理决策，[Lifecycle](../crates/oven-app/src/runtime/lifecycle.rs) 持有队首，[审批表](../crates/oven-app/src/runtime/permissions.rs)仅在内存中。CLI 单次查询、计划任务和自动唤醒不安装交互通道 | [共享会话与调度](../crates/oven-server/tests/shared.rs)、`permissions_headless_does_not_prompt_or_run_a_host_exception`、`observers_receive_neither_live_nor_replayed_approval_cards` |

### 已知限制

- 一张可见卡和最多 16 个等待项共用 FIFO。队列超限直接拒绝。相同命令的单次批准不能复用。已发出许可的回合在撤销或交接控制权时会保守地取消整轮，已经完成的操作不会回滚。
- 预览的 Ask 禁止直接执行宿主命令。Legacy 的 Ask 仍允许逐条审批，新增两步确认。Full Access 仅保留策略类型，尚无开启入口。
- 阶段 C 覆盖 MXC 进程隔离、受保护文件、链接与工作树路径、后代回收、子 Agent 的细粒度继承。当前文件工具仍按原有工作区语义执行，无法保证隐藏凭据文件。
- 阶段 D 还需覆盖启动时的 MCP 连接与插件激活、内部 Git、附件和上下文的隐式访问，以及更完整的 HTTP 策略。请求卡按控制权分发，普通工具记录、历史和诊断仍可能保留原始输入，请勿在命令或 URL 中传递秘密。此版没有验证真实公网的端到端连通性。
