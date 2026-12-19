<h2 id="hook-timing">钩子触发时机</h2>

想在运行命令前拦下某个操作，或在发出回答前再检查一遍？插件可以在这些时机运行一小段代码，这就是钩子。下面用一轮对话演示各个钩子在主智能体上的执行顺序。

跳转到 [session_start](#1-session_start) · [before_turn](#2-before_turn) · [before_step](#3-before_step) · [build_context](#4-build_context) · [before_tool_call](#5-before_tool_call) · [after_tool_call](#6-after_tool_call) · [after_step](#7-after_step) · [before_finish](#8-before_finish).

<h3 id="follow-one-turn">跟踪一轮对话</h3>

<div id="hook-walkthrough">

1. **开始本轮**
   - [`session_start`](#1-session_start) · 每个实例一次
   - 将输入写入历史
   - [`before_turn`](#2-before_turn) · 每轮一次

2. **第 1 步 · 运行工具**
   - [`before_step`](#3-before_step) · `ctx.index = 1`
   - [`build_context`](#4-build_context) → 模型
   - [`before_tool_call`](#5-before_tool_call) × 2
   - 并行执行

     <div class="hook-runs">
       <div><code>grep</code> <span>第二个完成</span></div>
       <div><code>file_read</code> <span>第一个完成</span></div>
     </div>

   - 保存 `grep` → `file_read`
   - [`after_tool_call`](#6-after_tool_call) × 2
   - [`after_step`](#7-after_step) · `ctx.final = false`

3. **第 2 步 · 检查草稿**
   - [`before_step`](#3-before_step) · `ctx.index = 2`
   - [`build_context`](#4-build_context) → 模型
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **continue**
   - 保留草稿，核查依据。

4. **第 3 步 · 接受回复**
   - [`before_step`](#3-before_step) · `ctx.index = 3`
   - [`build_context`](#4-build_context) → 模型
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **accept**
   - 保存会话

</div>

<h3 id="try-a-hook">试用钩子</h3>

将任意示例保存为 `.oven/plugins/<plugin-id>.js`。执行 `/plugins reload`，检查并批准插件。每个钩子声明一次。本轮钩子共享 `ctx.turn.id`、`ctx.mode` 和插件自己的 `ctx.turn.state`。

### 1. session_start

**每个新实例一次**，在注册检查后触发。清空对话会创建新实例，压缩则保留原实例。

<pre data-example="session_start"></pre>

### 2. before_turn

**输入写入历史后**、第 1 步之前触发。指令适用于本轮的每一步。

<pre data-example="before_turn"></pre>

### 3. before_step

**每次请求前**触发。示例将第一步限制为两个工具，之后使用常规权限。

<pre data-example="before_step"></pre>

### 4. build_context

**所有 before_step 钩子结束后**、调用模型前触发。两种钩子均接受 `instruction`、`tools` 和 `prefer_tools`。工具列表取交集，偏好不能授予权限。

<pre data-example="build_context"></pre>

### 5. before_tool_call

**解析每次调用后**、检查权限和批准之前触发。用 JavaScript 条件匹配名称和参数。

<pre data-example="before_tool_call"></pre>

- `bash` 搭配任意参数 → 阻止。
- `file_write` 搭配 `path = "README.md"` → 阻止。
- `file_write` 搭配 `path = "./README.md"` 或调用 `file_edit` → 正常检查。这里只按字面匹配。

返回 `null` 或 `{block = false}` 会继续检查。任何插件都可否决调用。无效 JSON 或未知工具可能在钩子前就失败。

### 6. after_tool_call

**所有结果写入历史后**，按请求顺序为每次调用触发一次。结果包括 `success`、`failed`、`rejected` 和 `cancelled`。

<pre data-example="after_tool_call"></pre>

### 7. after_step

**观察工具结果后**、步骤结束前触发。没有工具调用的回复标记为 `ctx.final = true`，仍需等待审查。

<pre data-example="after_step"></pre>

### 8. before_finish

**after_step 之后**，每份草稿一次。示例要求再检查一次，随后接受下一份草稿。

<pre data-example="before_finish"></pre>

- 返回 `null` 表示**接受**。
- **继续**时必须为下一次请求提供非空指令。多项请求在本轮预算内合并为一步。
- 返回 `{action = "abort", reason = "Missing evidence"}` 表示**中止**。中止优先于继续，并丢弃草稿。

<details>
<summary>回调顺序、状态与失败处理</summary>

- 先执行当前内置命令，再按 ID 顺序执行外部插件。普通提示词也会触发钩子。
- 上下文字段是副本。单轮标记写入 `ctx.turn.state`，实例标记写入 `ctx.session.state`。若 `before_tool_call` 需要 `ctx.index`，请在 `before_step` 中保存。
- 只有具备相应能力的 `after_tool_call`、`after_step` 和 `before_finish` 能请求读取工作区。读取和拦截应分属不同插件。委派读取可能触发拦截却没有对应观察事件。
- 每个回调限时两秒。`session_start` 出错阻止激活，请求钩子出错停止本轮，`before_tool_call` 出错或决策格式错误会拒绝该调用。
- 忽略观察结果。观察器、`before_turn` 和外部 `before_finish` 的错误会记录日志。内置命令自身的结束错误会停止工作流。
- 失败或取消可能跳过剩余钩子。审查时取消会丢弃草稿。

</details>
