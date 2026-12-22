# Desktop 长消息与会话断连问题

2026-12-22 记录于 macOS arm64，Oven `453f2954` Release。两个问题均在该提交复现。以下现象和代码位置均按修复前的提交记录。

**修复复测**　当前工作区已加入发送前检查、失败回滚、旧历史预压缩和分块传输。三轮长消息测试均保留草稿，未增加历史或断连。恢复 100,000,000 字节历史后可切回原会话继续发送。

复现使用独立 HOME、空项目、`xiaomi/mimo-v2.6-flash`、100 万 token 窗口和 90% 自动压缩阈值。每次提交新的 1,000 万 token 随机 ASCII 文本，每条恰好 10,000,000 字节。等待上一条报错后替换输入框里的草稿，在同一会话继续发送。不要在有未保存内容的会话中复现。

三轮均在前六次提交显示超窗错误，第七次断连。21 次尝试均失败，自动压缩触发 0 次。桌面与会话服务合计峰值分别为 2,918.13、2,952.22 和 3,016.24 MiB。

## 1. 超窗请求失败后，消息同时留在历史和草稿中

**复现与影响**　新会话提交一条超长消息，等错误提示出现，再替换草稿提交第二条。第一条就出现以下 Toast。

> agent error: provider: invalid request: estimated input tokens 3338753 exceed model's context_window 1000000

单条输入本身已超出窗口。首次拒绝符合窗口限制，但失败后桌面历史新增 1 条，输入框也恢复了原文。第二次估算升至 6,672,086 token，第六次达到 20,005,419。此时桌面历史为 6 条、60,000,000 字节，草稿另有 10,000,000 字节。运行记录显示这些请求均失败，没有生成已保存的会话正文，也没有触发自动压缩。持续重发会增加内存占用，还会使后续短消息难以发送。

**代码线索**　[代理在请求前将输入加入历史](https://github.com/guuzaa/oven/blob/453f2954a197c584c03403aabe08c46fbe85eda1/crates/oven-agent/src/runtime/agent/step.rs#L396)。[本地输入校验](https://github.com/guuzaa/oven/blob/453f2954a197c584c03403aabe08c46fbe85eda1/crates/oven-llm/src/provider/validate.rs#L207)按每 3 个字符约 1 token 估算，因此提示中的估算值与本组文本的精确分词数不同。[桌面在错误时恢复草稿](https://github.com/guuzaa/oven/blob/453f2954a197c584c03403aabe08c46fbe85eda1/crates/desktop/app/src/desktop/chat.rs#L361)。[自动压缩只在成功回合后检查](https://github.com/guuzaa/oven/blob/453f2954a197c584c03403aabe08c46fbe85eda1/crates/oven-app/src/runtime/turn.rs#L208)，降低触发比例也无法处理首条就超窗的输入。

**建议的回归检查**

- 在空会话和已有成功历史的会话中分别提交超长文本。校验失败后，成功历史和用量保持不变，输入框保留一份可编辑草稿。
- 清空草稿后发送短消息，确认请求不再携带被拒绝的文本。重复重试不应增加历史长度。
- 提示明确说明单条输入超限，建议缩短或拆分。另测历史将满、单条可容纳时的压缩行为。

## 2. 历史快照超过 64 MiB 后本地连接断开

**复现与影响**　在问题 1 的同一会话里连续发送。第六条后正文共 60,000,000 字节，第七条会使正文达到 70,000,000 字节，超过 67,108,864 字节的帧上限。桌面停在六条历史，显示以下 Toast。

> Oven connection lost: session disconnected. Work may have been interrupted. Reopen saved history and check tool results before retrying.

提示没有指出快照过大，且本次失败回合没有可供重新打开的历史文件。另一路复现是直接恢复一份正文 100,000,000 字节的历史，错误为 `unexpected end of file`。单会话对照测试中，临时将帧上限调至 128 MiB 后三轮均能恢复。即使问题 1 修复，已有的大历史仍可能触发该限制。

**代码线索**　[本地协议](session-wire.md)将完整历史作为单帧传输。[写入前检查帧长](https://github.com/guuzaa/oven/blob/453f2954a197c584c03403aabe08c46fbe85eda1/crates/oven-client/src/wire.rs#L55)，[服务端发送失败时退出写循环](https://github.com/guuzaa/oven/blob/453f2954a197c584c03403aabe08c46fbe85eda1/crates/oven-server/src/lib.rs#L170)，[客户端尝试恢复失败后报告断连](https://github.com/guuzaa/oven/blob/453f2954a197c584c03403aabe08c46fbe85eda1/crates/oven-client/src/lib.rs#L217)。本次看到的是客户端错误，未抓取服务端内部错误文本。

**建议的回归检查**

- 在帧上限的下方、边界和上方分别测试首次恢复与会话更新，以编码后的帧长为准，覆盖元数据带来的额外开销。
- 确保大历史可分段恢复，或明确提示容量限制并保留当前连接、可用历史和未发送草稿。确认不会重复提交或影响其他会话。
- 记录恢复峰值、失败后空闲内存及切换会话后的可用性，避免仅提高上限后将问题推迟到更大的快照。
