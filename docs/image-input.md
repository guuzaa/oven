# Oven 图片输入设计

本文覆盖用户发送截图、本地图片、多图对比、纯图片提问、后续追问和两端互相恢复会话。Agent 回答里的图片、MCP 返回的图片和离线报告见[可视化结果](visual-results/README.md)。已有 LLM 调用者仍可直接使用 URL 和 Base64。

## 核心决策

采用**会话附件目录 + 按内容哈希命名的二进制文件**。导入时保存快照，消息全程携带轻量引用。只有模型请求临时需要 Base64。复制或备份一个会话需要同时带上 JSONL 和同名附件目录。

| 方案 | 主要取舍 |
| --- | --- |
| 记录原路径 | 移动、覆盖原图会改变历史，剪贴板也没有稳定路径 |
| 每个会话独立附件目录（推荐） | 会话内去重，删除、迁移和排查简单，跨会话可能重复 |
| 全局 SHA-256 文件库 | 跨会话去重，但删除需协调多进程、草稿、老会话和孤儿回收 |
| SQLite BLOB | 可集中管理，但仍要协调数据库和 JSONL 两处提交，单独复制会话更复杂 |

先沿用现有 Session 的单写者锁。等实际重复占用值得引入全局回收时，再切换存储后端。引用没有路径，后端迁移无需改消息结构。

## 使用

- Desktop 支持点击回形针、拖放到输入框，或粘贴截图和复制的 PNG、JPEG 文件（⌘V / Ctrl+V）。剪贴板中的 TIFF、BMP 位图会转为 PNG。点击缩略图放大，点击右上角 ×、遮罩或按 Esc 关闭，发送前用行内项上的 ×、Backspace 或 Delete 移除。多图或正文中间的图片按出现顺序在文字中标为 `[Image 1]`、`[Image 2]` 等。单张结尾图片沿用原说明文字。通过 `@` 补全选中的图片只插入路径。
- TUI 用 `/attach <路径>` 添加文件，支持带空格的路径。相对路径以工作区根目录为准。`/paste-image` 或 Ctrl+V 可从运行 Oven 的机器上粘贴截图或一次复制的多个 PNG、JPEG 文件。图片以高亮的 `[image]` 出现在输入框内，方向键可整块跨过，按一次 Backspace 或 Delete 就能删除对应图片。手动输入的同名文字会原样保留。也可以用 `/detach N` 移除第 N 张。按 Alt+P 预览光标前的图片，光标前没有图片时预览第一张。`/preview N` 用彩色字符预览草稿或最近一条图片消息中的第 N 张，默认第 1 张。任意键退出预览。
- 支持无文字图片及多图对比。忙碌时由运行时统一排队。图片单独开启新一轮，文本可在当前轮工具结果返回时追加。
- 发送后，后续提问和压缩会把有效上下文中的图片传给当前模型。切换服务商前请考虑这一点。压缩成功后，新会话只保留摘要，需要继续看原图时请重新附上。

## 消息格式

```json
{"type":"message","timestamp":1800000000000,"role":"user","content":[{"type":"text","text":"这个报错是什么原因？"},{"type":"image","source":{"type":"asset","id":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","media_type":"image/png","width":1280,"height":720,"bytes":173824}}]}
```

```text
<sessions_dir>/
  <session_id>.jsonl
  <session_id>.assets/
    <sha256>.png
    <sha256>.jpg
```

## 数据流和边界

1. [oven-app 图片导入](../crates/oven-app/src/images.rs) 在后台验证静态 PNG 或 JPEG，按方向旋转、重新编码，剪贴板像素转 PNG。每条 1–4 张，单张输入文件和处理结果各不超过 10 MiB、2400 万像素、最长边 16384 像素。每条处理后共 20 MiB。摘要对应实际保存的字节，原文件不受影响。
2. [oven-proto](../crates/oven-proto/src/input.rs) 保留纯文本 Chat(String)，另有 Images { text, images }。ImageRef 包含摘要、格式、尺寸、字节数，以及仅限进程内的 ImageReader。草稿共享内存快照，已保存的消息按需从所属会话读取。序列化会跳过 reader。TUI 和 Desktop 通过[本地会话连接](../crates/oven-client/src/wire/attachments.rs)提交图片。草稿的图片字节紧跟在消息帧之后，接收端校验后重新绑定读取器。已保存的图片只传元数据，两端按需读取共享会话目录中的附件。
3. [Runtime](../crates/oven-app/src/runtime/turn.rs) 检查模型能力和历史图片总量。保存时先写同目录临时文件再原子发布，复用已有文件前校验摘要。写图失败时不会调用模型。无持久化模式使用内存快照。
4. [Agent](../crates/oven-agent/src/runtime/agent/request.rs) 把用户文字和有序图片放在一条消息中。普通请求和 compact 都只在临时请求中展开图片，不修改共享历史。整个上下文的图片原始字节上限为 32 MiB。模型输入校验暂按每张 1024 token 估算，实际用量以服务商返回为准。
5. [Completions](../crates/oven-llm/src/provider/completions/encoder.rs) 对图文使用 text 和 image_url 数组，纯文本沿用字符串。[Responses](../crates/oven-llm/src/provider/responses/encoder.rs) 使用 input_text 和 input_image。未解析的引用会报错。两个编码器均无需访问本地路径。

## 会话生命周期

Desktop 在输入页的 Block 中保存图片引用。回复中的图片和文字按原顺序归入回复页。长内容的显示分片不会生成新附件。详见[会话页](desktop-markdown.md#session-pages)。

Desktop 和 TUI 在发送前只将粘贴的图片保存在内存中。从草稿移除图片后不会留下附件文件。发送时只写入仍在消息中的图片，原始文件和历史消息引用的图片不受影响。

[Session](../crates/oven-app/src/core/session.rs) 的 v3 新增 asset 来源，写入前递归检查结构化图片，拒绝内联载荷。旧 v1/v2 会话继续按原版本写纯文本。首次添加图片时复制旧记录到新 v3 会话，原文件保留。旧版客户端无法打开 v3。手工构造的旧内联图片记录没有自动外置工具。

会话恢复只绑定读取器，预览和模型请求时才读取并检查摘要及元数据。缺图或损坏会阻止含该图的请求，恢复对应文件或回退后可重试。回退期间草稿仍可使用原附件，下次独占打开并成功读取 v3 会话时清理未引用的哈希文件。删除会话时删除同名附件目录。clear 和 compact 保留旧会话。会话附件以普通文件存储，备份和分享时注意截图中的敏感内容。

## 范围

用户图和工具图共享附件目录。MCP 结果的 `ToolResult.images` 只保存图片引用，传给模型的工具结果保留文本和 `asset:` 地址。仅展示给用户的图片不要求模型支持视觉，也不占用户图片输入配额。旧会话缺少此字段时按空列表处理。
