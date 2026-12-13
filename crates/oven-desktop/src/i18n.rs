//! Compile-time bilingual catalog. Only the presentation layer resolves text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    Zh,
    En,
}
macro_rules! catalog {
    ($($key:ident: $zh:literal, $en:literal;)+) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum Key { $($key,)+ }
        impl Locale {
            pub fn get(self,key:Key)->&'static str{
                match (self,key) { $((Self::Zh,Key::$key)=>$zh, (Self::En,Key::$key)=>$en,)+ }
            }
        }
        #[cfg(test)]
        #[test]
        fn catalog_has_no_empty_strings(){
            for key in [$(Key::$key,)+] {
                for lang in [Locale::Zh,Locale::En] {assert!(!lang.get(key).trim().is_empty());}
            }
        }
    }
}

catalog! {
    Image:"图片","Image";
    ImageMissing:"图片不可用","Image unavailable";
    Importing:"正在读取图片…","Loading image…";
    WorkedFor:"用时","Worked for";
    Activity:"处理过程","Activity";
    Preferences:"设置","Settings";
    Handoff:"交接到新对话","Hand off to new chat";
    HandoffRequests:"用户要求与约束（摘录）","User requests and constraints (excerpts)";
    HandoffReply:"上一轮回复（摘录，需核对）","Previous reply (excerpt, verify before relying on it)";
    HandoffFailures:"次失败","failed edits";
    HandoffVerify:"请先核对当前代码和未完成事项，验证已有改动后继续。","Check the current code and outstanding tasks. Verify existing changes before continuing.";
    Memory:"项目记忆","Project memory";
    NoteInstruction:"导入项目指令","Import instructions";
    NoteReference:"导入历史资料","Import reference";
    NotePreference:"人工偏好与指令","Preferences and instructions";
    NoteFact:"项目事实与资料","Project facts and references";
    NoteReview:"请核对来源和内容，保存后写入项目记忆。正文最多 4,000 字。","Review the source and text before saving to project memory. Limit 4,000 characters.";
    CompactNotes:"压缩对话并提取记忆","Summarize and extract notes";
    ConfirmCompact:"将调用当前模型，可能产生费用。后续对话使用摘要继续，原会话保留。已验证的项目事实可能写入项目记忆。","This calls the current model and may incur costs. Continue from a summary while keeping the original session. Verified facts may be saved to project memory.";
    CodeChanged:"关联代码已变化，请核对正文后更新或标记过期。","Referenced code changed. Review this note and edit or deprecate it.";
    CodeMatches:"关联文件与记录的版本一致。","Referenced files match the recorded revision.";
    CodeUnknown:"无法核对关联版本，请手动检查。","Could not compare the recorded revision. Review it manually.";
    NoteSearch:"搜索标题、正文或来源","Search summaries, text or sources";
    NoteSummary:"摘要","Summary";
    NoteBody:"正文","Note text";
    NoteSave:"保存","Save";
    NoteEmpty:"没有匹配的项目记忆","No matching project notes";
    NoteBusy:"正在处理项目记忆…","Updating project notes…";
    NoteSource:"来源","Source";
    NoteOld:"已过期","Deprecated";
    NoteExpire:"标记过期","Mark deprecated";
    NoteConfirm:"确认保存并标记过期","Save and deprecate";
    NoteChanged:"原文已更新。请复制要保留的内容，取消编辑后重新加载。","This note changed. Copy your edits, cancel and reload.";
    Environment:"运行环境","Environment";
    MissingTool:"未在 PATH 中找到","Missing from PATH";
    ToolHint:"仅检查可执行文件路径。安装工具或修改 PATH 后请重启 Oven。","Checks executable paths only. Restart Oven after changing PATH or installing tools.";
    Language:"界面语言","Language";
    UserConfig:"用户配置","User configuration";
    EditConfig:"打开 config.toml","Open config.toml";
    Reveal:"显示位置","Show in folder";
    Reload:"重新加载","Reload";
    Timeout:"请求超时（秒）","Request timeout (seconds)";
    Retries:"失败重试次数","Retry limit";
    Iterations:"每轮最大步数","Step limit per turn";
    ConfigHint:"保存后对新会话生效。项目的 .oven.toml 可覆盖这些值。","Applies to new chats. Project .oven.toml settings can override these values.";
    ConfigSaved:"已保存，新会话将使用新配置。","Saved for new chats.";
    BadConfig:"无法读取配置，请打开 config.toml 检查。","Cannot read settings. Check config.toml.";
    BadNumbers:"请输入整数。超时和步数必须大于零，重试次数可为零。","Use whole numbers. Timeout and steps must be positive. Retries can be zero.";
    ConfigChanged:"配置已在其他地方更改，请重新加载后再保存。","Settings changed elsewhere. Reload before saving.";
    ConfigFailed:"无法写入用户配置，请检查文件权限。","Cannot save settings. Check file permissions.";
    RecentFailed:"无法保存最近项目","Could not save recent projects";
    ModelHint:"打开项目后即可选择模型并配置服务商。","Open a project to select a model and configure a provider.";
    Open:"打开项目","Open project";
    Choose:"选择一个项目","Choose a project";
    ChooseHint:"选择你信任的文件夹，Oven 将在其中读取文件、执行命令和保存变更。","Choose a trusted folder. Oven can read files, run commands and save changes there.";
    New:"新建对话","New chat";
    PinChat:"置顶对话","Pin chat";
    UnpinChat:"取消置顶","Unpin chat";
    DeleteChat:"删除对话","Delete chat";
    ConfirmDelete:"永久删除这条对话及其草稿？此操作无法撤销，项目文件不受影响。","Permanently delete this chat and its draft? This cannot be undone. Project files will be kept.";
    CancelDelete:"取消","Cancel";
    ChatBusy:"请等对话空闲后再删除。","Wait for the chat to become idle before deleting it.";
    ShowSidebar:"展开侧栏","Show sidebar";
    HideSidebar:"收起侧栏","Hide sidebar";
    ChatActions:"对话操作","Chat actions";
    RemoveImage:"移除图片","Remove image";
    NoModels:"暂无可用模型。请配置服务商，或直接输入模型 ID。","Configure a provider or enter a model ID to get started.";
    NoModelMatch:"没有匹配的模型。仍可输入完整的模型 ID 切换。","No matching models. You can still enter a full model ID to switch.";
    Projects:"项目","Projects";

    Search:"搜索项目或对话","Search projects and chats";
    NoMatch:"未找到匹配的项目或对话","No matching projects or chats";
    Opening:"正在打开项目…","Opening project…";
    NoDirectory:"项目目录不可用","Project folder is unavailable";
    NoStore:"未找到会话存储目录","Session storage is unavailable";
    Closed:"会话已关闭","Session closed";
    Expired:"请求已失效，请检查当前状态","This request is no longer active.";
    SaveFailed:"无法保存语言偏好","Could not save your language preference";
    Providers:"选择服务商","Choose a provider";
    CustomProvider:"自定义服务商","Custom provider";
    CustomHint:"使用兼容 OpenAI 的服务地址","Use an OpenAI-compatible endpoint";
    ProxyHint:"需要兼容 OpenAI 的代理地址","Requires an OpenAI-compatible proxy";
    Configured:"已配置","Configured";
    Protocol:"接口协议","API protocol";
    ModelId:"模型 ID","Model ID";
    Optional:"可选","Optional";
    WindowLimit:"上下文窗口（tokens）","Context window (tokens)";
    OutputLimit:"最大输出（tokens）","Max output (tokens)";
    ReservedProvider:"这是内置服务商的名称，请返回列表选择，或使用其他名称。","Choose this built-in provider from the list or use a different name.";
    InvalidModel:"请输入此服务商的模型 ID，不要包含空格。","Enter a model ID for this provider without spaces.";
    InvalidLimits:"Token 限制必须为正整数，最大输出不能超过上下文窗口。","Token limits must be positive integers. Output cannot exceed the context window.";
    SaveModel:"保存并使用","Save and use";
    SavedDefaults:"留空的模型和地址沿用已保存的配置。","Blank model and URL fields keep saved values.";
    BaseUrl:"服务地址","Base URL";
    SetupHint:"保存到 Oven 用户配置，供桌面端和命令行使用。","Saved to your Oven configuration for desktop and CLI.";
    Provider:"例如 my-proxy","e.g. my-proxy";
    ApiCredential:"API Key","API key";
    Endpoint:"https://…/v1","https://…/v1";
    InvalidProvider:"请填写服务商名称，不能包含空格、/、: 或 =。","Enter a provider name without spaces, /, : or =.";
    InvalidCredential:"请填写 API Key，不能包含空格。","Enter an API key without spaces.";
    InvalidUrl:"请填写有效的 HTTP 或 HTTPS 服务地址，不能包含查询参数或片段。","Enter a valid HTTP or HTTPS base URL without a query or fragment.";
    Connecting:"正在连接模型服务…","Connecting to provider…";
    WaitForTurn:"本轮结束后可保存","Save when the turn finishes";
    Save:"保存配置","Save settings";
    Settings:"模型设置","Model settings";
    Models:"选择模型","Select a model";
    Switch:"切换模型","Use model";
    Configure:"添加模型","Add model";
    GoBack:"返回","Back";
    Back:"返回对话","Back to chat";
    Dismiss:"关闭","Dismiss";
    Restore:"恢复输入","Restore draft";
    TraceEvent:"事件","Event";
    TraceStart:"起点","Start";
    TraceDuration:"耗时","Duration";
    TraceTitle:"执行时间线","Execution timeline";
    TraceEmpty:"当前对话暂无记录。请在本轮结束后重新加载。","No traces for this chat. Reload after the turn ends.";
    ByModel:"按模型","By model";
    ByTask:"按任务","By task";
    TraceLoading:"正在读取执行记录…","Loading traces…";
    TracePartial:"部分记录不完整","Some records are incomplete";
    TraceOlder:"上一次","Older";
    TraceNewer:"下一次","Newer";
    Task:"任务","Task";
    UnknownCost:"费用未知","Cost unknown";
    EstimatedCost:"预估","Est.";
    TraceTurn:"对话轮次","Turn";
    TraceModel:"模型请求","Model";
    TraceRejected:"已拒绝","Rejected";
    TracePending:"本次运行暂无已结束的步骤","No finished steps in this run yet";
    GitDiff:"Git 差异","Git diff";
    GitScope:"当前项目中已跟踪文件相对 HEAD 的所有变更，包含其他人的修改。","All tracked changes under this folder since HEAD, including edits outside this chat.";
    GitLoading:"正在读取 Git 差异…","Reading Git diff…";
    Changes:"文件变更","Changes";
    NoChanges:"暂无文件变更","No changes yet";
    Edit:"修改","Edit";
    NoDetail:"无详细内容","No details";
    ChangesHint:"文件写入、编辑和失败原因会按路径汇总。","Writes, edits and failures appear here, grouped by path.";
    Start:"从哪里开始？","What are we working on?";
    StartHint:"选择一种工作方式，或直接输入任务。","Choose how to work, or type a task below.";
    AgentHelp:"直接执行任务，可修改文件和运行命令。","Work directly, edit files and run commands.";
    PlanHelp:"分解任务并跟踪进度，也可修改文件和运行命令。","Plan and track steps. Can also edit files and run commands.";
    AskHelp:"阅读项目并回答问题。运行命令前需你批准。","Read and explain the project. Commands require approval.";
    Draft:"描述任务，输入 @ 引用项目文件…","Describe a task or type @ to mention a project file…";
    MentionKeys:"↑ ↓ 选择   ·   Tab / Enter 插入   ·   Esc 关闭","↑ ↓ select   ·   Tab / Enter insert   ·   Esc dismiss";
    FindingFiles:"正在查找文件…","Finding files…";
    NoFiles:"没有匹配的文件","No matching files";
    AnswerHint:"输入其他回答…","Type a different answer…";
    Latest:"回到最新消息","Jump to latest";
    Running:"执行中…","Working…";
    Checklist:"任务清单","Checklist";
    TodoDone:"已完成","Done";
    TodoActive:"进行中","In progress";
    TodoPending:"待办","Pending";
    TodoCancelled:"已取消","Cancelled";
    Recovering:"部分流式内容缺失，轮次结束后将刷新记录","Stream interrupted. History will refresh when the turn ends.";
    WaitingModel:"等待模型响应","Waiting for model";
    Thought:"思考过程","Reasoning";
    Thinking:"正在思考","Thinking";
    Generating:"正在输出","Generating";
    Stopping:"正在停止…","Stopping…";
    Stop:"停止","Stop";
    Reject:"拒绝","Reject";
    Approve:"允许本次","Allow once";
    Skip:"跳过","Skip";
    Skipped:"已跳过此问题","Question skipped";
    Question:"提问","Question";
    End:"结束","End";
    Continue:"继续","Continue";
    Answer:"回答","Reply";
    Send:"发送","Send";
    Keys:"Enter 发送   ·   Shift + Enter 换行","Enter to send   ·   Shift + Enter for a new line";
    Options:"↑ ↓ 选择   ·   Enter 确认","↑ ↓ to select   ·   Enter to confirm";
    CopyError:"复制完整错误信息","Copy full error";
    Copy:"复制","Copy";
    Expand:"展开","Expand";
    Collapse:"收起","Collapse";
    Failed:"失败","Failed";
    Stopped:"已停止","Stopped";
    Tool:"工具结果","Tool result";
    Waiting:"等待回答","Needs input";

    Retry:"重试","Retry";
    ProviderName:"服务商","Provider";
    ActiveModel:"当前模型","Current model";
    FreeAnswer:"也可以在下方输入回答","Or type your own answer below";
    Review:"确认请求","Review request";
    AskQuestion:"需要你回答","Question";
    FilterModels:"搜索或输入模型 ID","Search or enter a model ID";
}

impl Locale {
    pub fn parse(tag: &str) -> Option<Self> {
        match tag
            .trim()
            .split(['-', '_', '.'])
            .next()?
            .to_ascii_lowercase()
            .as_str()
        {
            "zh" => Some(Self::Zh),
            "en" => Some(Self::En),
            _ => None,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh-CN",
            Self::En => "en",
        }
    }
    pub fn other(self) -> Self {
        match self {
            Self::Zh => Self::En,
            Self::En => Self::Zh,
        }
    }
    pub fn token_usage(
        self,
        usage: oven_llm::Usage,
        window: Option<u32>,
        provider_ms: u64,
    ) -> String {
        fn percent(part: u32, total: u32) -> String {
            if total == 0 {
                return "—".into();
            }
            let tenths = u64::from(part) * 1000 / u64::from(total);
            if part > 0 && tenths == 0 {
                "<0.1%".into()
            } else if tenths.is_multiple_of(10) {
                format!("{}%", tenths / 10)
            } else {
                format!("{}.{}%", tenths / 10, tenths % 10)
            }
        }
        let context = percent(
            usage.input_tokens.saturating_add(usage.output_tokens),
            window.unwrap_or_default(),
        );
        let cache = percent(usage.cache_read_tokens, usage.input_tokens);
        let speed = if provider_ms == 0 || usage.output_tokens == 0 {
            "—".into()
        } else {
            format!(
                "{:.1}",
                f64::from(usage.output_tokens) * 1000. / provider_ms as f64
            )
        };
        match self {
            Self::Zh => format!("上下文 {context}  ·  缓存命中 {cache}  ·  {speed} tokens/s"),
            Self::En => format!("Context {context}  ·  Cache hit {cache}  ·  {speed} tokens/s"),
        }
    }

    pub fn age(self, seconds: u64) -> String {
        let (n, zh, en) = match seconds {
            0..60 => {
                return match self {
                    Self::Zh => "刚刚",
                    Self::En => "now",
                }
                .into();
            }
            60..3600 => (seconds / 60, "分钟", "m"),
            3600..86400 => (seconds / 3600, "小时", "h"),
            86400..2592000 => (seconds / 86400, "天", "d"),
            2592000..31536000 => (seconds / 2592000, "个月", "mo"),
            _ => (seconds / 31536000, "年", "y"),
        };
        format!("{n}{}", if self == Self::Zh { zh } else { en })
    }
    pub fn edits(self, n: usize) -> String {
        match self {
            Self::Zh => format!("{n} 次修改"),
            Self::En if n == 1 => "1 edit".into(),
            Self::En => format!("{n} edits"),
        }
    }
}

// Keep dynamic labels unresolved while the user switches languages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Caption {
    Local(Key),
    Original(String),
    Approval(String, String),
    Limit(usize),
    Step(usize, Key),
    Process(usize, usize, usize, usize),
}
impl From<String> for Caption {
    fn from(v: String) -> Self {
        Self::Original(v)
    }
}
impl From<Key> for Caption {
    fn from(v: Key) -> Self {
        Self::Local(v)
    }
}
impl Caption {
    pub fn render(&self, lang: Locale) -> String {
        match self {
            Self::Local(key) => lang.get(*key).into(),
            Self::Original(s) => s.clone(),
            Self::Approval(name, body) => match lang {
                Locale::Zh => format!("请求执行 {name}\n{body}"),
                Locale::En => format!("Allow {name}?\n{body}"),
            },
            Self::Limit(n) => match lang {
                Locale::Zh => format!("已达到 {n} 步上限，是否继续？"),
                Locale::En => format!("Reached the step limit ({n}). Continue?"),
            },
            Self::Process(thoughts, tools, messages, failed) => {
                let mut parts = Vec::new();
                if *thoughts > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{thoughts} 段思考"),
                        Locale::En => format!("Reasoning × {thoughts}"),
                    });
                }
                if *tools > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{tools} 次工具调用"),
                        Locale::En => format!("Tool calls × {tools}"),
                    });
                }
                if *messages > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{messages} 条消息"),
                        Locale::En => format!("Messages × {messages}"),
                    });
                }
                if *failed > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{failed} 次失败"),
                        Locale::En => format!("{failed} failed"),
                    });
                }
                parts.join(" · ")
            }
            Self::Step(n, stage) => match lang {
                Locale::Zh => format!("第 {n} 步 · {}", lang.get(*stage)),
                Locale::En => format!("Step {n} · {}", lang.get(*stage)),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_usage_uses_response_time_and_does_not_double_count_cache() {
        let usage = oven_llm::Usage {
            input_tokens: 80,
            output_tokens: 20,
            cache_read_tokens: 50,
            reasoning_tokens: 8,
        };
        assert_eq!(
            Locale::Zh.token_usage(usage, Some(400), 500),
            "上下文 25%  ·  缓存命中 62.5%  ·  40.0 tokens/s"
        );
        assert_eq!(
            Locale::En.token_usage(usage, None, 0),
            "Context —  ·  Cache hit 62.5%  ·  — tokens/s"
        );
        assert!(
            Locale::En
                .token_usage(usage, Some(200000), 500)
                .contains("<0.1%")
        );
        assert_eq!(
            Locale::Zh.token_usage(Default::default(), Some(8192), 0),
            "上下文 0%  ·  缓存命中 —  ·  — tokens/s"
        );
    }

    #[test]
    fn compact_sidebar_times() {
        assert_eq!(Locale::Zh.age(59), "刚刚");
        assert_eq!(Locale::En.age(60), "1m");
        assert_eq!(Locale::En.age(30 * 86400), "1mo");
        assert_eq!(Locale::Zh.age(30 * 86400), "1个月");
    }
    #[test]
    fn regional_tags_and_dynamic_labels() {
        assert_eq!(Locale::parse("zh_Hans_CN.UTF-8"), Some(Locale::Zh));
        assert_eq!(Locale::parse("EN-us"), Some(Locale::En));
        assert_eq!(Locale::parse("de-DE"), None);
        let caption = Caption::Approval("example".into(), "用户文本".into());
        assert_eq!(caption.render(Locale::En), "Allow example?\n用户文本");
        assert_eq!(Locale::En.edits(1), "1 edit");
        assert_eq!(Locale::En.edits(3), "3 edits");
    }
}
