# Oven v0.3.0 Lua 插件开发报告

> 这份报告记录了发布前的 Lua 原型。当前仅内置 QuickJS，详见 [D30 决策记录](plugin-decisions.md) 和 [JavaScript 插件指南](quickjs.md)。

2026-12-14 · `plugin` 分支 · 对照版本 `9c4b40d`（v0.2.0）

## 结论

Lua 插件是 v0.3.0 的主功能。CLI 与 Desktop 共用一套授权、调度和会话逻辑。已有单文件、目录包、Markdown 模板、命令、纯计算工具和生命周期 Hook。可从[使用指南](plugins.md)开始试用。发布版本号、标签和现有下载保持不变。

**轻量化 harness 是选型前提。** 下文的性能数据来自当时的插件实现。当前[默认运行时](runtime.md)也使用 Lua 实现内置工具和命令，未启用外部插件时仍会用到 Lua。启用外部插件后各实例独立维护 Lua 状态，按需共用一条工作线程。代价是两个客户端都带有解释器，一段耗时的同步 Lua 计算可能让其他实例等待。无插件的 RSS 和制品均有增长，后续优化要优先看默认路径。完整选型过程见[技术决策记录](plugin-decisions.md)。

## 交付与使用

| 范围 | 实现与验证 |
| --- | --- |
| 运行时 | [oven-lua](../crates/oven-lua/src/) 静态嵌入 Lua 5.4。每实例 8 MiB Lua 堆、16 个等待位置，满时直接报错。单 VM 按入队顺序执行。取消和禁用独立于队列。验证纯计算、异步等待、满队列、递归路径、错误初始化和 JSON 形状。 |
| 授权和管理 | [App 注册表](../crates/oven-app/src/runtime/plugins.rs) 捕获用户与项目源码。授权绑定规范路径和包含声明的完整快照。换版先审阅差异，注册失败保留旧版。停用先取消，随后移除注册和该版本的本地授权。 |
| 命令和提示词 | 保留内置同步命令。插件命令通过异步队列启动 Turn，检查代次。实测等待零调用、正常出队一次、排队期间禁用零调用。模型请求测试验证临时指令、本轮上下文与历史分离。 |
| 工具与 Loop | Rust 控制模型、工具权限、审批、顺序、预算和历史。验证字符统计、拒绝调用、两个插件合并为一次继续、观察 Hook 异常、终止优先和落盘恢复。中止测试记录 123 输入和 45 输出 Token，Trace 保留实际用量，回滚及重开后的该轮用量为零。 |
| 双端 | 两端跟随共享状态更新命令。以伪终端驱动 release TUI，验证 Ctrl+Y 仅填入命令、Enter 确认、实际请求、落盘与撤销。Desktop 隔离测试在无模型配置时审阅目录包，确认命令、模板、工具和 Hook 一起注册并撤销。内置项目窗口检查覆盖首次对话、恢复和无效项目退出码。 |
| 文档 | [LuaLS 声明](lua/oven.lua)、[单文件示例](../examples/plugins/review.lua)、[目录包](../examples/plugins/review/)、[分阶段策略](../examples/plugins/plan-execute.lua)、README、Desktop 文档及[网站路线图](../scripts/worker/website/src/pages/roadmap.astro)。原计划中的项目知识保留，暂未分配版本。 |

首次使用需要复制示例、运行 `/plugins inspect review`、确认授权、输入 `/review`。Desktop 可点击确认，终端按 Ctrl+Y 再按 Enter。已有会话中新增文件需 `/plugins reload`。停止用 `/plugins disable review`。排查启动故障时设置 `OVEN_NO_PLUGINS=1` 后重新启动。无需单独安装 Lua。

## 启动、内存和制品

同一台 macOS arm64、Rust 1.100.1、release、锁定依赖。进程使用临时 HOME 和空项目，不连接模型。每组先单独记录一次启动，再交替运行 21 轮，p95 取排序后第 20 个样本。时间为从创建进程到第一行输出，App 内部计时从进入样例主函数到会话就绪。就绪 RSS 来自进程暂停时的 ps，峰值来自 wait4。CLI 入口使用 `--version`，会话使用真实 AppBuilder，均未测绘制首帧或模型首次响应。

### 最终构建的热启动

| 场景 | 进程 p50 / p95（ms） | App p50（ms） | 就绪 RSS p50（KiB） | 峰值 RSS p50（KiB） |
| --- | ---: | ---: | ---: | ---: |
| 基线 CLI | 6.028 / 6.187 | — | — | 9,648 |
| 当前 CLI | 5.948 / 6.280 | — | — | 9,600 |
| 基线单会话 | 6.660 / 6.950 | 1.873 | 11,184 | 12,576 |
| 当前无插件 | 6.933 / 7.155 | 1.747 | 11,984 | 13,072 |
| 发现一个未授权文件 | 6.934 / 7.469 | 1.866 | 12,304 | 13,168 |
| 启用一个命令插件 | 6.955 / 7.308 | 1.956 | 13,056 | 13,808 |
| 当前 4 个空会话 | 7.562 / 7.812 | 2.611 | 12,896 | 13,840 |
| 当前 4 个会话各启用 8 个插件 | 11.289 / 11.786 | 6.054 | 14,784 | 15,616 |

- 无插件单会话就绪 RSS 比基线多 **800 KiB**。启用一个命令插件比当前空会话多 1,072 KiB。4 个会话同时保留 32 个 VM 比 4 个空会话多 1,888 KiB，启动中位数多 3.727 ms。复测第二组 21 轮，差值分别为 800 KiB、1,088 KiB、1,920 KiB 和 3.682 ms。样例插件很小，不能按这个增量推算任意插件的内存。
- 无插件单会话热启动比基线分别慢 0.273 和 0.102 ms。**首次执行波动大**。中间构建的 CLI 有过 963.7 ms 和 2.10 s 的首次执行，随后同一文件约 6 ms。本次最终构建的两个 CLI 在测量前已做过制品检查。当前新编译会话样例首次 551 ms，第二组首次 7.2 ms。未清空系统缓存，无法据此归因于 Lua。发布前应在干净系统上复核签名包的首次打开。
- Desktop 在相同临时项目与历史样例下运行 `--window-check`，用 wait4 读取窗口进程峰值。每版预热一次，交替测 5 次。基线中位 126,416 KiB（126,192–126,592），当前 126,992 KiB（126,384–127,040），增量 **576 KiB**，两组区间有重叠。该数据包含原生窗口和项目操作，不代表空闲 RSS。
- [D01 与 D11](plugin-decisions.md) 比较了执行器和回调。32 个实例下共享线程样例的 RSS 低 848 KiB。尺寸优化后单实例回调 p50 / p95 为 10.46 / 17.63 µs。这些是选型阶段的独立样例数据。

### 单文件制品

| 可执行文件 | 基线（字节） | 当前（字节） | 增量 | gzip 6 基线 → 当前（字节） |
| --- | ---: | ---: | ---: | ---: |
| CLI | 33,099,120 | 35,257,616 | +2,158,496（6.52%） | 11,330,138 → 12,042,128 |
| Desktop | 41,225,280 | 43,394,768 | +2,169,488（5.26%） | 14,134,603 → 14,868,645 |

`otool -L` 核对两者均无需动态 Lua 库。压缩值用于相同参数下比较，未计签名、应用包和安装器。保留 mlua、mlua-sys 和 oven-lua 三个包的尺寸优化，其余包沿用原配置。单项实验观察到约 0.9 MB 的节省，后续增加会话恢复、校验等功能，最终增量以上表为准。

## 复现

先在独立目录提取基线，再把同一份测量入口复制进去。脚本在临时目录构造已知测试插件和授权记录，退出后清理。多会话按顺序打开并同时保留。

```sh
base=$(mktemp -d)
git archive 9c4b40d | tar -x -C "$base"
mkdir -p "$base/crates/oven-app/benches"
cp crates/oven-app/benches/profile_session.rs "$base/crates/oven-app/benches/"
printf '\n[[bench]]\nname = "profile_session"\nharness = false\n' >> "$base/crates/oven-app/Cargo.toml"
for root in "$base" "$PWD"
do
  cli=oven-tui
  if [ -d "$root/crates/oven-cli" ]; then cli=oven-cli; fi
  (cd "$root" && cargo build --release --locked -p "$cli" -p oven-desktop &&
    cargo build --release --locked -p oven-app --bench profile_session \
      --message-format=json-render-diagnostics > target/release/profile_session.jsonl)
done
python3 scripts/profile-plugins.py "$base/target/release" target/release
cargo run --release --locked -p oven-lua --example profile -- 32
python3 crates/oven-desktop/package/package_check.py target/release --cli-only
cargo test --release --locked -p oven-desktop --features e2e --test window
```

## 验证与发布边界

- `cargo test --workspace --locked --offline --no-fail-fast` 通过。按每个顶层测试目标的最终结果统计，1,966 项通过，0 项失败，13 项忽略，未重复计入 Desktop 隔离子进程。部分测试会绑定本地模拟服务端口，沙箱内曾有 5 项受限，放开本地测试环境后全量复测通过。一次后续全量运行中，既有测试 `trace_budget_keeps_the_latest_even_if_oversized` 的清理数为 0，预期 1。未改断言或实现，单项和最终全量复测均通过，原因未确定。
- `cargo fmt --all --check`、`cargo clippy --workspace --all-targets --locked --offline -- -D warnings` 和 `git diff --check` 通过。
- macOS CLI 和 Desktop 均以 release 制品通过 /review 首次对话检查。本机模拟模型要求参数和临时指令各出现一次，Desktop 还检查临时内容不会写入会话。CLI 通过不同进程完成审阅、授权、运行和撤销。另验证跳过全部插件、源码修改后停用、相同脚本换项目后仍需授权。同名目录包需要独立授权，修改其中的 Lua 模块也会使旧授权失效。脚本还会故意打开无效项目并断言失败退出，因此日志含一次预期的窗口失败。
- 新增覆盖决策中取消、追加步骤取消、预算用尽、回调超时后复用、双端候选回滚、排队撤回、注册冲突、压缩后复用、清空和多会话隔离。继续和中止的来源 ID 保存在 Trace，默认精简 Trace 不记录插件返回的原因。
- 官网 `astro check` 无诊断，`node --test tests/*.test.ts` 8 项通过，`astro build` 生成 5 个页面。
- 已用 Rust 1.100.1、Zig 和 LLVM 在隔离的临时目录将 `oven-lua` 的 `profile` 样例、CLI 和 Desktop 交叉编译至 `x86_64-pc-windows-gnu`。标准库按本机工具链清单校验。`oven.exe` 和 `oven-desktop.exe` 的 debug 制品均包含 `Lua 5.4.9` 和 `lua_newstate` 字符串，`llvm-readobj --coff-imports` 分别列出 31 和 41 条导入库记录，均无 Lua DLL。GPUI 交叉 debug 构建使用占位着色器，结果只用于验证链接。
- Windows 两端和 Linux CLI 未在本机执行。Windows 原生 release 仍需带 SDK 的环境编译着色器。现有 CI 覆盖多平台，发布前需取得对应构建和测试结果。未上传或发布任何制品。
- 本次使用模拟模型验证消息、历史和调度。双端各有独立的交互测试，尚未逐项手工走完所有流式取消、项目切换、升级与回放组合。没有测量全天运行的内存趋势。
- 仅启用可信来源。进程内 VM 有资源限制，不能提供操作系统级隔离。宿主只做基本对象校验，复杂 JSON Schema 由工具实现自行检查。子 Agent 看不到主 Agent 的插件。会话旁的摘要文件仅用于缺失提示，单独复制历史时可能丢失提示。
- Plan & Execute 可通过现有 Hook 表达。暂缓独立协程策略、PTC 和 Agent 自动生成并启用插件。没有增加 JS 或 WASM 运行时。

## 2026-12-15 增补　按改动目标循环

[loop.lua](../runtime/commands/loop.lua) 注册 [`/loop <目标>`](plugins.md#loop-over-a-change-goal)。每轮先实施再复核，所有轮次共享当前 Turn 的步数预算。复核使用同一个模型和上下文，结论仍需结合测试证据判断。复核以自然语言收尾。复核阶段通过 `loop_retry` 提交具体的返工任务。连续两次请求同一项修正，或返工期间没有成功调用工具时，停止返工并说明阻碍。默认配置已内置该命令，仅在用户输入 `/loop` 时运行。

- 命令出队后分配 Turn ID，命令回调与后续 Hook 共用该轮状态。未增加依赖。全量复测 1,967 项通过、13 项忽略，Clippy 通过。覆盖空目标、工具调用、要求返工、完成、阻塞、非标准输出、次数上限和后续普通请求。
- macOS release CLI 连接本地模拟模型，四次流式请求完成两轮。两次复核只暴露 `glob`、`grep` 和 `file_read`。没有用真实模型评价改动质量，未单独在 Desktop 手工运行该示例。
- 对照上表的插件版，当前 CLI 35,256,352 字节，Desktop 43,410,800 字节。无插件单会话热启动 p50 7.229 → 6.866 ms，就绪 RSS 12,032 → 12,000 KiB。首次样本 555 → 819 ms，受缓存和首次执行影响，未据此归因。此处测量默认路径，实际循环耗时和用量取决于工具步骤和复核次数。
