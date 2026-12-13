# Oven 图片输入设计

本期覆盖用户发送截图、本地图片、多图对比、纯图片提问、后续追问和两端互相恢复会话。模型生成图片、下载远程 URL、MCP 图片结果、工具读图及子代理传图另行设计。已有 LLM 调用者仍可直接使用 URL 和 Base64。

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

- Desktop 支持点“+ 图片”、拖放到输入框和粘贴截图（⌘V / Ctrl+V）。点击缩略图放大，点击遮罩或按 Esc 关闭，发送前用 × 移除。
- TUI 用 `/attach <路径>` 添加文件，支持带空格的路径。相对路径以项目根目录为准。`/paste-image` 或 Ctrl+V 读取运行 Oven 的机器上的系统剪贴板。图片以高亮的 `[image]` 出现在输入框内，方向键可整块跨过，按一次 Backspace 或 Delete 就能删除对应图片。手动输入的同名文字会原样保留。也可以用 `/detach N` 移除第 N 张。`/preview N` 用彩色字符预览草稿或最近一条图片消息中的第 N 张，默认第 1 张。任意键退出预览。
- 支持无文字图片及多图对比。忙碌时 TUI 图片在本地排队，作为下一轮发送，文本插话仍走 Steer。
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
2. [oven-proto](../crates/oven-proto/src/input.rs) 保留纯文本 Chat(String)，另有 Images { text, images }。ImageRef 包含摘要、格式、尺寸、字节数，以及仅限进程内的 ImageReader。草稿共享内存快照，已保存的消息按需从所属会话读取。序列化会跳过 reader。当前两端均在进程内提交，远程传输需要额外的附件上传和绑定步骤。
3. [Runtime](../crates/oven-app/src/runtime/turn.rs) 检查模型能力和历史图片总量。保存时先写同目录临时文件再原子发布，复用已有文件前校验摘要。写图失败时不会调用模型。无持久化模式使用内存快照。
4. [Agent](../crates/oven-agent/src/runtime/agent/request.rs) 把用户文字和有序图片放在一条消息中。普通请求和 compact 都只在临时请求中展开图片，不修改共享历史。整个上下文的图片原始字节上限为 32 MiB。模型输入校验暂按每张 1024 token 估算，实际用量以服务商返回为准。
5. [Completions](../crates/oven-llm/src/provider/completions/encoder.rs) 对图文使用 text 和 image_url 数组，纯文本沿用字符串。[Responses](../crates/oven-llm/src/provider/responses/encoder.rs) 使用 input_text 和 input_image。未解析的引用会报错。两个编码器均无需访问本地路径。

## 会话生命周期

[Session](../crates/oven-app/src/core/session.rs) 的 v3 新增 asset 来源，写入前递归检查结构化图片，拒绝内联载荷。旧 v1/v2 会话继续按原版本写纯文本。首次添加图片时复制旧记录到新 v3 会话，原文件保留。旧版客户端无法打开 v3。手工构造的旧内联图片记录没有自动外置工具。

会话恢复只绑定读取器，预览和模型请求时才读取并检查摘要及元数据。缺图或损坏会阻止含该图的请求，恢复对应文件或回退后可重试。回退期间草稿仍可使用原附件，下次独占打开并成功读取 v3 会话时清理未引用的哈希文件。删除会话时删除同名附件目录。clear 和 compact 保留旧会话。会话附件以普通文件存储，备份和分享时注意截图中的敏感内容。

## 范围

本期处理用户图片输入。生成图片、工具和 MCP 图片返回、自动下载远程图片以及子代理传图留待后续设计。独立调用 oven-llm 仍可直接使用 Base64 和 URL。
