# Oven 如何向用户展示 Agent 的结果

在回答里先给出结论。单张图可放在正文里，需要对比时把图片放在同一行。用户可以从右侧工作台预览离线报告。需要运行应用时，沿用 Browser。

[打开离线 HTML](report.html) · [查看 PNG](report.png) · [查看数据背景](../performance/chat-links-2026-12-26/fixed/README.md)

## P0 · 回答中的图片和工具附件

在以仓库根目录为工作区的 Oven Desktop 里，可以直接使用这段 Markdown。

```markdown
256 条引用时，修复后 5 轮都恢复了高亮。修复前 5 轮都跳过了。

![引用恢复耗时，单位为毫秒](docs/visual-results/report.png)

[完整报告](docs/visual-results/report.html) · [逐轮数据](docs/performance/chat-links-2026-12-26/fixed/runs.csv)
```

在对比表里，用实际截图路径替换示例文件名。工作区相对路径对应当前文件，`asset:<digest>` 对应当前会话的附件。

```markdown
| 场景 | 浅色 | 深色 |
| --- | --- | --- |
| Toast 总览 | ![浅色总览](light.png) | ![深色总览](dark.png) |
| 错误详情 | [查看](error-light.jpg) | [查看](error-dark.jpg) |
```

- **表格**在单元格内显示图片图标和「查看」，悬停可读描述和来源。同一格多张图合并为「查看 N 张」。图文混排时保留可选文字。点击从该格的第一张开始，按 ←、→ 或点击箭头按从左到右的顺序循环，仅限当前行。每次切图重置缩放和平移。单图隐藏切换按钮。按 0 复位，按 Esc 关闭。表格渲染、历史加载和滚动不读取这些图的内容。图片缺失时可重试，也可以继续切图。[解析](../../crates/desktop/app/src/desktop/view/markdown.rs) · [加载和展示](../../crates/desktop/app/src/desktop/view/transcript/media.rs) · [行内预览状态](../../crates/desktop/app/src/desktop/session/images/row.rs)
- **正文**继续显示缩略图，点击放大，滚轮缩放，拖动平移。工作区图片沿用受限目录读取。HTTP(S) 图片每次下载前要确认来源，禁止重定向。受限权限配置会阻止下载，切到远程图片也不会自动联网。[解码限制](../../crates/oven-app/src/images.rs)
- **MCP**成功返回的直接图片块支持静态 PNG、JPEG。每个结果检查前 4 个图片块，单文件最多 10 MiB、2400 万像素、最长边 16384 像素，处理后合计最多 20 MiB。损坏、超限、格式不符或写入失败时保留工具的其他文字并说明原因。嵌入资源、资源链接和工具错误结果仍以文字呈现。[导入处理](../../crates/oven-app/src/capabilities/mcp/client.rs)
- **会话**在 v3 中按内容摘要保存工具附件。历史记录保留 `ToolResult.images` 元数据，新建分支时复制对应附件。旧版会话继续使用文字占位，无持久化时只在内存中保留。工具行自带查看入口，Agent 可以在回答里引用工具返回的 `asset:` 地址。模型和压缩请求只接收工具文字及引用，用户主动上传的图片仍按原规则发送。[请求构造](../../crates/oven-agent/src/runtime/agent/request.rs) · [会话附件](../image-input.md)
- **终端和导出**可用 TUI 的 `/preview N` 查看草稿或最近一条有附件的消息。导出的 Markdown 保留原始引用，不会打包图片或工作区文件。[终端图片](../oven-tui.md#images) · [回答导出](../desktop.md)

## P1 · 离线报告

完整回答里的本地 `.html` 和 `.htm` 文件链接附有「预览」和「源码」。普通点击链接仍打开编辑器。选择「预览」才会读取报告和创建独立视图。再次预览会重新读取已保存的文件，未保存修改会保留在编辑器。按 Esc 收起工作台，切到源码、关闭页签或换会话会释放报告。Linux 或预览失败时可查看源码和回答中的静态图。

[示例报告](report.html)使用 CSS、单选按钮和 `details`。在「正文首帧」和「恢复或跳过」之间切换，展开底部说明。前一个指标几乎没变，后一个指标在 256 条引用时从等待 113.15 ms 后跳过，变为 19.74 ms 时已恢复。两个结果状态不同，不能只比较耗时倍数。

![引用恢复复测](report.png)

- 输入为工作区内的 UTF-8 单文件，沿用编辑器 256 KiB 限制。通过受限根目录打开一次，检验同一个文件句柄。预览不映射项目目录，不启动本地服务。[文件读取](../../crates/desktop/app/src/desktop/workbench/files.rs)
- 宿主重新生成允许的 HTML 元素、属性和内容安全策略。支持标题、段落、列表、表格、内嵌 CSS、单选和多选、折叠明细、进度和度量。标签必须配对，最多 8192 个元素、1024 行表格、64 层嵌套。脚本、事件属性、表单、嵌入页面和引用外部资源的报告请改用 Browser。最终文档须小于 2 MiB。[模板与原生配置](../../crates/desktop/app/src/desktop/workbench/report/page.rs)
- macOS 和 Windows 复用 Wry。预览使用独立隐私视图，关闭页面脚本，不注册 Browser 控制和消息处理程序，拒绝离开空白文档、弹窗和下载。切换到其他弹层会隐藏原生视图。[生命周期](../../crates/desktop/app/src/desktop/workbench/report.rs) · [Wry 0.53.5](https://docs.rs/wry/0.53.5/wry/struct.WebViewBuilder.html#method.with_html) · [WebView2 设置](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security)

### 验证

```sh
cargo test --offline -p oven-desktop --bin oven-desktop visual_results
cargo test --offline -p oven-desktop --bin oven-desktop report_
cargo test --offline -p oven-app --lib mcp_image
cargo test --offline -p oven-desktop --test browser_check -- --ignored
```

最后一项需要 macOS 或 Windows 图形会话。交互测试覆盖两种主题、780 × 580 和 1080 × 760 窗口、跨分片长表格、会话附件、缺失文件、权限和报告回退。原生测试验证指标切换、展开说明、页面脚本禁用和导航限制，macOS 还测试报告取得焦点后的 Esc。

## 按任务选展示方式

| 场景 | 用户操作 | 启动、内存和包体的取舍 | 建议 |
| --- | --- | --- | --- |
| 少量精确数字、状态、变更清单 | 直接读、选择、复制 Markdown 表格 | 现有原生布局，无新依赖 | 默认提供文字结论 |
| 截图、效果对比、流程图、单张统计图 | 看图、点击放大，按需打开源文件 | 现有解码路径。内存随像素增长，缩略图与原图分开缓存 | 图文用 PNG，照片可用 JPEG。SVG、Mermaid 保留源文件，有可用渲染器时附 PNG |
| 固定几个视角的报告 | 点「预览」后在右侧切换、展开 | macOS 和 Windows 已依赖 Wry。按需创建一个视图，增加预览逻辑和打开时的 WebView 成本 | 优先试无脚本单文件 HTML。首版只接收受控模板 |
| 多次重复的小型条形图、折线图 | 悬停读值、键盘选择、复制数据 | GPUI 可避免启动 WebView，需维护坐标轴、标签、主题和无障碍 | 高频需求明确后再做少量原生图型 |
| 需要路由、接口或复杂 JS 的应用 | 用户打开明确的 HTTP(S) 地址 | 复用 Browser，另有服务进程、端口和生命周期成本 | 沿用项目已有启动方式和审批，结束时清理本次启动的服务 |
| 工具驱动的筛选器、表单、实时看板 | 用户操作后重新调用工具 | 需要双向协议、权限校验和运行时隔离，开发维护成本最高 | 有双向交互需求再评估 MCP Apps |

同一结果可以同时提供多种表示。Jupyter 的一个输出可按 MIME 类型包含文字、图片和结构化数据。Oven 可以沿用这种选择方式，二进制通过文件引用传递。[Jupyter 输出格式](https://nbformat.readthedocs.io/en/latest/format_description.html#display-data)

声明式图表也要控制资源来源。Vega-Lite 支持内联数据、URL 数据和可跳转的图形标记。若引入，应只支持明确允许的字段和内联数据。MCP Apps 则适合需要宿主与工具双向通信的场景。[Vega-Lite 数据](https://vega.github.io/vega-lite/docs/data.html) · [图形链接](https://vega.github.io/vega-lite/docs/mark.html) · [MCP Apps](https://modelcontextprotocol.io/extensions/apps/overview)

## 离线报告实测

样例取自[修复前](../performance/chat-links-2026-12-26/runs.csv)和[修复后](../performance/chat-links-2026-12-26/fixed/runs.csv)的五个单条回答场景，各 5 轮，共 50 条记录。分别对 `main_first_ms` 和 `main_settled_ms` 取中位数。HTML 内嵌汇总值，使用单选按钮、CSS 和 `details`，无脚本、外部字体、CDN 或本地服务。PNG 从同一页隐藏控件后截取。

| 本机测项 | 结果 |
| --- | --- |
| 交互与排版 | 320、440、640、800 CSS px，各测深浅主题。8 组均可切换指标、展开说明并通过页面横向溢出检查 |
| 单份文件 | HTML 6,740 B，PNG 125,569 B，1280 × 958。后者解码为单份 RGBA8 约 4.68 MiB |
| 640 px 浅色，独立进程 5 次 | 从创建配置到 WebKit 报告加载完成分别为 146.49、145.04、152.49、147.38、139.33 ms，中位数 146.49 ms |
| 测试进程峰值 RSS | 5 次中位数 104.33 MiB。包含 AppKit、WebView 宿主与导图，不含独立 WebKit 子进程，不代表 Oven 新增内存 |

测试环境为 macOS 27.2 arm64，Swift 6.4。先完成宽度和主题检查，再做五轮测试。禁用页面 JavaScript，测试驱动从宿主调用 DOM 模拟点击。计时不含读文件、交互检查和导图。该实验验证展示方式，未测 Oven 首帧、发布包增量、Windows 或 Linux，也未验证任意 HTML 的隔离性。小文件仍有创建视图的成本，因此建议用户点击后才加载。

在 macOS 图形会话中进入本目录，使用[测试程序](check.swift)复测。仅用于随附的固定样例。

```sh
work=$(mktemp -d)
swiftc -parse-as-library check.swift -o "$work/check"
for theme in light dark; do
  for width in 320 440 640 800; do
    "$work/check" "$width" "$theme" "$work/$theme-$width.png"
  done
done
for n in 1 2 3 4 5; do
  /usr/bin/time -l "$work/check" 640 light "$work/trial-$n.png"
done
```

## 后续范围

报告和工作区图片目前反映打开时的文件。冻结历史版本、导出资源包、原生图表和有双向通信的工具页面需要单独设计。评估性能时，应将上面的独立样例计时与实际客户端的会话滚动、连续开关和进程内存分开记录。
