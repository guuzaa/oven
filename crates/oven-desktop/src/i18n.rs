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
    Preferences:"设置","Settings";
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
    Setup:"连接模型服务","Connect a provider";
    SetupHint:"保存到 Oven 用户配置，供桌面端和命令行使用。","Saved to your Oven configuration for desktop and CLI.";
    Provider:"服务商，例如 deepseek 或 openai","Provider, e.g. deepseek or openai";
    ApiCredential:"API Key","API key";
    Endpoint:"服务地址（可选）","Base URL (optional)";
    InvalidProvider:"请填写服务商和 API Key，字段内不能包含空格","Enter a provider and API key without spaces.";
    InvalidUrl:"服务地址中不能包含空格","The service URL cannot contain spaces.";
    Connecting:"正在连接模型服务…","Connecting to provider…";
    WaitForTurn:"本轮结束后可保存","Save when the turn finishes";
    Save:"保存配置","Save settings";
    Settings:"模型设置","Model settings";
    Models:"选择模型","Select a model";
    Switch:"切换模型","Use model";
    Configure:"配置服务商","Configure provider";
    Back:"返回对话","Back to chat";
    Dismiss:"关闭","Dismiss";
    Restore:"恢复输入","Restore draft";
    Changes:"文件变更","Changes";
    NoChanges:"暂无文件变更","No changes yet";
    ChangesHint:"成功的文件写入和编辑会按路径汇总。","File writes and edits will appear here, grouped by path.";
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
    pub fn token_usage(self, used: u32, window: Option<u32>) -> String {
        let label = match self {
            Self::Zh => "上下文",
            Self::En => "Context",
        };
        let Some(limit) = window.filter(|&n| n > 0) else {
            return format!("{label} {used} tokens");
        };
        let percent = u64::from(used) * 100 / u64::from(limit);
        let share = if used > 0 && percent == 0 {
            "<1%".into()
        } else {
            format!("{percent}%")
        };
        format!("{label} {used} / {limit} tokens · {share}")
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
    fn token_usage_handles_unknown_windows_and_small_shares() {
        assert_eq!(Locale::Zh.token_usage(0, None), "上下文 0 tokens");
        assert_eq!(Locale::En.token_usage(32, Some(0)), "Context 32 tokens");
        assert_eq!(
            Locale::Zh.token_usage(32, Some(128000)),
            "上下文 32 / 128000 tokens · <1%"
        );
        assert_eq!(
            Locale::En.token_usage(32000, Some(128000)),
            "Context 32000 / 128000 tokens · 25%"
        );
        assert_eq!(
            Locale::Zh.token_usage(0, Some(8192)),
            "上下文 0 / 8192 tokens · 0%"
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
