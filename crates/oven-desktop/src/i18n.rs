//! Compile-time multilingual catalog. Only the presentation layer resolves text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    Zh,
    En,
    Ja,
    Ko,
}
macro_rules! catalog {
    ($($key:ident: $zh:literal, $en:literal, $ja:literal, $ko:literal;)+) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum Key { $($key,)+ }
        impl Locale {
            pub fn get(self,key:Key)->&'static str{
                match key {
                    $(Key::$key => match self {
                        Self::Zh => $zh, Self::En => $en, Self::Ja => $ja, Self::Ko => $ko,
                    },)+
                }
            }
        }
        #[cfg(test)]
        #[test]
        fn catalog_has_no_empty_strings(){
            for key in [$(Key::$key,)+] {
                for lang in Locale::ALL {assert!(!lang.get(key).trim().is_empty());}
            }
        }
    }
}

catalog! {
    AddImage:"添加图片","Attach image","画像を添付","이미지 첨부";
    Plugins:"插件","Plugins","プラグイン","플러그인";
    NoPlugins:"当前项目暂无插件","No plugins for this project","このプロジェクトにはプラグインがありません","현재 프로젝트에 플러그인이 없습니다";
    PluginActive:"已启用","Enabled","有効","사용 중";
    PluginInactive:"未启用","Inactive","無効","사용 안 함";
    Outline:"对话目录","Conversation outline","会話の目次","대화 목차";
    ResizeChat:"拖动调整对话宽度","Drag to resize conversation","ドラッグして会話の幅を調整","드래그하여 대화 너비 조절";
    EnablePlugin:"批准并启用","Approve and enable","承認して有効にする","승인 후 사용";
    DisablePlugin:"停用","Disable","無効にする","사용 중지";
    InspectPlugin:"查看插件","Inspect plugin","プラグインを確認","플러그인 확인";
    Trace:"执行记录","Trace","実行履歴","실행 기록";
    Effort:"推理强度","Reasoning","推論の強度","추론 강도";
    GenericEffort:"通用推理强度","Reasoning (generic)","推論の強度（汎用）","일반 추론 강도";
    GenericEffortHint:"模型未声明支持的档位，服务商可能忽略或拒绝所选强度。","This model does not list supported levels. The provider may ignore or reject your choice.","対応する強度が不明なため、プロバイダーが指定を無視または拒否する場合があります。","지원되는 강도가 명시되지 않아 제공업체가 선택을 무시하거나 거부할 수 있습니다.";
    EffortOn:"开启","On","オン","켜기";
    EffortOff:"关闭","Off","オフ","끄기";
    EffortMinimal:"最低","Minimal","最小","최소";
    EffortLow:"低","Low","低","낮음";
    EffortMedium:"中","Medium","中","중간";
    EffortHigh:"高","High","高","높음";
    EffortExtra:"极高","Extra high","非常に高い","매우 높음";
    EffortMax:"最高","Max","最大","최대";
    ModelKeys:"↑ ↓ 选择模型，Enter 切换","↑ ↓ to select a model, Enter to switch","↑ ↓ でモデルを選択、Enter で切り替え","↑ ↓ 모델 선택, Enter 전환";
    EditModelKeys:"↑ ↓ 选择模型，Enter 编辑配置","↑ ↓ to select a model, Enter to edit settings","↑ ↓ でモデルを選択、Enter で設定を編集","↑ ↓ 모델 선택, Enter 설정 편집";
    NoteStart:"暂无项目记忆。可以导入项目指令或参考资料。","No project notes yet. Import instructions or reference material to get started.","メモはまだありません。指示や参考資料をインポートできます。","프로젝트 메모가 없습니다. 지침이나 참고 자료를 가져오세요.";
    Image:"图片","Image","画像","이미지";
    ImageMissing:"图片不可用","Image unavailable","画像を表示できません","이미지를 표시할 수 없습니다";
    Importing:"正在读取图片…","Loading image…","画像を読み込み中…","이미지 불러오는 중…";
    Cut:"剪切","Cut","切り取り","잘라내기";
    Paste:"粘贴","Paste","貼り付け","붙여넣기";
    Fork:"从这里创建分支","Branch from here","ここから分岐","여기서 분기";
    DeleteProject:"删除本项目所有对话","Delete all project chats","プロジェクトの全会話を削除","프로젝트 채팅 삭제";
    ConfirmProject:"永久删除本项目的全部对话、分支、附件和草稿，并从最近项目中移除？此操作无法撤销。项目文件会保留。","Permanently delete all chats, branches, attachments and drafts in this project? This cannot be undone. Oven will remove the project from Recents and keep its files.","全チャット、分岐、添付ファイル、下書きを削除しますか？元に戻せません。最近の一覧から削除されますが、プロジェクトファイルは保持されます。","프로젝트의 모든 대화, 분기, 첨부 파일 및 초안을 삭제할까요? 취소할 수 없습니다. 최근 목록에서 제거되며 프로젝트 파일은 유지됩니다.";
    WorkedFor:"用时","Worked for","所要時間","소요 시간";
    Activity:"处理过程","Activity","処理履歴","작업 내역";
    Preferences:"设置","Settings","設定","설정";
    Handoff:"交接到新对话","Hand off to new chat","新しいチャットに引き継ぐ","새 채팅으로 넘기기";
    HandoffRequests:"用户要求与约束（摘录）","User requests and constraints (excerpts)","ユーザーの要望と制約（抜粋）","사용자 요청 및 제약 사항 (발췌)";
    HandoffReply:"上一轮回复（摘录，需核对）","Previous reply (excerpt, verify before relying on it)","前回の回答（抜粋、要確認）","이전 답변 (발췌, 확인 필요)";
    HandoffFailures:"次失败","failed edits","件の編集に失敗","건 편집 실패";
    HandoffVerify:"请先核对当前代码和未完成事项，验证已有改动后继续。","Check the current code and outstanding tasks. Verify existing changes before continuing.","現在のコードと未完了の作業を確認し、既存の変更を検証してから続けてください。","현재 코드와 남은 작업을 확인하고 기존 변경 사항을 검증한 후 계속하세요.";
    Memory:"项目记忆","Project memory","プロジェクトメモリ","프로젝트 메모리";
    NoteInstruction:"导入项目指令","Import instructions","指示をインポート","지침 가져오기";
    NoteReference:"导入历史资料","Import reference","資料をインポート","참고 자료 가져오기";
    NotePreference:"偏好与指令","Preferences and instructions","設定と指示","환경설정 및 지침";
    NoteFact:"项目事实与资料","Project facts and references","プロジェクトの事実と資料","프로젝트 정보 및 자료";
    NoteReview:"请核对来源和内容，保存后写入项目记忆。正文最多 4,000 字。","Review the source and text before saving to project memory. Limit 4,000 characters.","保存前に出典と本文を確認してください。本文は4,000文字以内です。","프로젝트 메모리에 저장하기 전에 출처와 본문을 확인하세요. 본문은 최대 4,000자입니다.";
    CompactNotes:"压缩对话并提取记忆","Summarize and extract notes","会話を要約してメモを抽出","대화 요약 및 메모 추출";
    ConfirmCompact:"将调用当前模型，可能产生费用。后续对话使用摘要继续，原会话保留。已验证的项目事实可能写入项目记忆。","This calls the current model and may incur costs. Continue from a summary while keeping the original session. Verified facts may be saved to project memory.","現在のモデルを呼び出すため、料金が発生する場合があります。元の会話を残し、要約から会話を続けます。確認済みの事実がプロジェクトメモリに保存される場合があります。","현재 모델을 호출하므로 비용이 발생할 수 있습니다. 원본 대화를 유지하고 요약을 바탕으로 계속합니다. 확인된 프로젝트 정보는 메모리에 저장될 수 있습니다.";
    CodeChanged:"关联代码已变化，请核对正文后更新或标记过期。","Referenced code changed. Review this note and edit or deprecate it.","関連コードが変更されました。内容を確認して更新するか、廃止してください。","관련 코드가 변경되었습니다. 내용을 검토한 후 수정하거나 사용 중단으로 표시하세요.";
    CodeMatches:"关联文件与记录的版本一致。","Referenced files match the recorded revision.","関連ファイルは記録済みのバージョンと一致します。","관련 파일이 기록된 버전과 일치합니다.";
    CodeUnknown:"无法核对关联版本，请手动检查。","Could not compare the recorded revision. Review it manually.","バージョンを照合できません。手動で確認してください。","버전을 비교할 수 없습니다. 직접 확인하세요.";
    NoteAll:"全部","All","すべて","전체";
    NoteCurrent:"有效","Current","有効","유효";
    NoteSearch:"搜索 ID、摘要、正文或来源","Search ID, summary, text or source","ID、要約、本文、出典を検索","ID, 요약, 본문 또는 출처 검색";
    NoteSummary:"摘要","Summary","要約","요약";
    NoteBody:"正文","Note text","本文","본문";
    NoteSave:"保存","Save","保存","저장";
    NoteEmpty:"没有匹配的项目记忆","No matching project notes","該当するメモがありません","일치하는 메모 없음";
    NoteBusy:"正在处理项目记忆…","Updating project notes…","メモを更新中…","메모 업데이트 중…";
    NoteSource:"来源","Source","出典","출처";
    NoteOld:"已过期","Deprecated","廃止済み","사용 중단됨";
    NoteExpire:"标记过期","Mark deprecated","廃止する","사용 중단";
    NoteConfirm:"确认保存并标记过期","Save and deprecate","保存して廃止","저장 후 사용 중단";
    NoteChanged:"原文已更新。请复制要保留的内容，取消编辑后重新加载。","This note changed. Copy your edits, cancel and reload.","元の内容が変更されました。編集内容をコピーし、キャンセルして再読み込みしてください。","원본이 변경되었습니다. 수정 내용을 복사하고 취소한 후 다시 불러오세요.";
    General:"通用设置","General","一般設定","일반 설정";
    DefaultMode:"新会话权限模式","Default chat mode","新規チャットのモード","새 채팅 모드";
    DefaultModeHint:"Ask 只读，Agent 和 Plan 可修改文件","Ask is read-only. Agent and Plan can edit files.","Ask は読み取り専用、Agent と Plan は編集可能","Ask는 읽기 전용이며 Agent와 Plan은 편집 가능";
    AutoMode:"默认","Default","既定","기본";
    Appearance:"外观","Appearance","外観","테마";
    Light:"浅色","Light","ライト","라이트";
    Dark:"深色","Dark","ダーク","다크";
    System:"跟随系统","System","システム","시스템";
    FontSize:"字号大小","Font size","文字サイズ","글꼴 크기";
    ChatOnly:"只影响会话内容的字号","Applies to chat messages only","チャット本文のみに適用","채팅 내용에만 적용";
    Steps:"工作步骤展示","Work steps","作業ステップ","작업 단계";
    FoldAfter:"回答结束后收起","Collapse after reply","回答後に折りたたむ","답변 후 접기";
    KeepOpen:"保持展开","Keep expanded","展開したまま","펼친 상태 유지";
    FoldedReplies:"收起后显示的回复","Replies when collapsed","折りたたみ時の表示","접었을 때 표시";
    FinalOnly:"最终回复","Final reply","最後の回答","최종 답변";
    AllReplies:"全部回复","All replies","すべての回答","모든 답변";
    Language:"界面语言","Language","表示言語","표시 언어";
    Mcp:"MCP 服务器","MCP servers","MCP サーバー","MCP 서버";
    Skills:"技能","Skills","スキル","스킬";
    SkillHint:"新建用户技能，下一次对话生效。项目 .oven/skills 下的同名技能优先。","Create a user skill for new chats. Project skills in .oven/skills take precedence.","ユーザースキルは新しいチャットに適用されます。.oven/skills の同名スキルが優先されます。","새 채팅에 적용됩니다. 프로젝트 .oven/skills의 같은 이름이 우선합니다.";
    SkillName:"技能名称","Skill name","スキル名","스킬 이름";
    BadSkill:"请填写全部内容。名称只允许字母、数字、连字符和下划线。","Complete all fields. Use letters, numbers, hyphens or underscores in names.","全項目を入力してください。名前には文字、数字、ハイフン、下線が使えます。","모든 항목을 입력하세요. 이름에는 문자, 숫자, 하이픈, 밑줄만 허용됩니다.";
    SkillExists:"技能目录已存在，请换一个名称。","Skill folder already exists. Choose another name.","既存のフォルダーです。別の名前を指定してください。","이미 있는 폴더입니다. 다른 이름을 선택하세요.";
    AddSkill:"新建技能","Create skill","スキルを作成","스킬 만들기";
    McpHint:"仅编辑用户配置的 [mcps] 部分。清空后保存会移除全部用户服务器。","Edit only [mcps]. Saving an empty section removes all user servers.","[mcps] のみ編集できます。空で保存すると全ユーザーサーバーを削除します。","[mcps]만 편집하세요. 비워서 저장하면 사용자 서버가 모두 삭제됩니다.";
    BadMcp:"请检查 TOML 格式，每个 [mcps.名称] 需填写 command 或 HTTP(S) url。","Check TOML. Each [mcps.name] needs a command or HTTP(S) URL.","各 [mcps.名前] に command または HTTP(S) url が必要です。","TOML을 확인하세요. [mcps.이름]에 command 또는 HTTP(S) url이 필요합니다.";
    EditMcp:"高级配置 · TOML","Advanced · TOML","詳細設定 · TOML","고급 설정 · TOML";
    McpAdd:"添加服务器","Add server","サーバーを追加","서버 추가";
    McpIntro:"连接本地工具或远程服务。保存后对新会话生效。","Connect local tools or remote services. Changes apply to new chats.","ローカルツールやリモートサービスに接続します。新しいチャットから適用されます。","로컬 도구나 원격 서비스를 연결합니다. 새 채팅부터 적용됩니다.";
    McpEmpty:"尚未添加 MCP 服务器","No MCP servers yet","MCP サーバーはまだありません","아직 MCP 서버가 없습니다";
    McpLocal:"本地命令","Local command","ローカルコマンド","로컬 명령";
    McpRemote:"远程地址","Remote URL","リモート URL","원격 URL";
    McpName:"服务器名称","Server name","サーバー名","서버 이름";
    McpNameExample:"例如 docs","e.g. docs","例　docs","예시 docs";
    McpCommand:"启动命令","Command","起動コマンド","실행 명령";
    McpCommandExample:"例如 npx 或可执行文件路径","e.g. npx or an executable path","例　npx または実行ファイルのパス","예시 npx 또는 실행 파일 경로";
    McpArgs:"启动参数（可选，每行一个）","Arguments (optional, one per line)","引数（任意、1 行に 1 つ）","인수 (선택 사항, 한 줄에 하나씩)";
    McpToml:"[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"";
    McpArgsExample:"例如 -y","e.g. -y","例　-y","예시 -y";
    McpUrl:"https://example.org/mcp","https://example.org/mcp","https://example.org/mcp","https://example.org/mcp";
    McpProject:"项目配置","Project settings","プロジェクト設定","프로젝트 설정";
    McpDuplicate:"该名称已存在，请换一个名称。","This name is already in use.","この名前は使用中です。","이미 사용 중인 이름입니다.";
    McpBadName:"请填写服务器名称。","Enter a server name.","サーバー名を入力してください。","서버 이름을 입력하세요.";
    McpBadCommand:"请填写启动命令，参数请单独填写。","Enter a command and put arguments in the separate field.","起動コマンドと引数は別々に入力してください。","명령과 인수를 별도로 입력하세요.";
    McpBadUrl:"请输入完整的 HTTP 或 HTTPS 地址。","Enter a full HTTP or HTTPS URL.","完全な HTTP または HTTPS URL を入力してください。","전체 HTTP 또는 HTTPS URL을 입력하세요.";
    McpRemove:"移除服务器","Remove server","サーバーを削除","서버 삭제";
    McpConfirm:"确认移除","Confirm removal","削除を確定","삭제 확인";
    McpAdvancedHint:"环境变量和请求头可在高级配置中编辑。","Edit environment variables and headers in advanced settings.","環境変数とヘッダーは詳細設定で編集できます。","환경 변수 및 헤더는 고급 설정에서 편집하세요.";
    UserConfig:"用户配置","User configuration","ユーザー設定","사용자 설정";
    EditConfig:"打开 config.toml","Open config.toml","config.toml を開く","config.toml 열기";
    Reveal:"显示位置","Show in folder","フォルダで表示","폴더에서 보기";
    Reload:"重新加载","Reload","再読み込み","새로고침";
    Timeout:"请求超时（秒）","Request timeout (seconds)","タイムアウト（秒）","요청 제한 시간(초)";
    Retries:"失败重试次数","Retry limit","再試行回数","재시도 횟수";
    Iterations:"每轮最大步数","Step limit per turn","1ターンの最大ステップ数","턴당 최대 단계 수";
    ConfigHint:"保存后对新会话生效。项目的 .oven.toml 可覆盖这些值。","Applies to new chats. Project .oven.toml settings can override these values.","新しいチャットに適用されます。プロジェクトの .oven.toml が優先されます。","새 채팅에 적용됩니다. 프로젝트의 .oven.toml 설정이 우선합니다.";
    ConfigSaved:"已保存，新会话将使用新配置。","Saved for new chats.","保存しました。新しいチャットから適用されます。","저장했습니다. 새 채팅부터 적용됩니다.";
    BadConfig:"无法读取配置，请打开 config.toml 检查。","Cannot read settings. Check config.toml.","設定を読み込めません。config.toml を確認してください。","설정을 읽을 수 없습니다. config.toml을 확인하세요.";
    BadNumbers:"请输入整数。超时和步数必须大于零，重试次数可为零。","Use whole numbers. Timeout and steps must be positive. Retries can be zero.","整数を入力してください。タイムアウトとステップ数は1以上、再試行回数は0以上です。","정수를 입력하세요. 제한 시간과 단계 수는 1 이상, 재시도 횟수는 0 이상이어야 합니다.";
    ConfigChanged:"配置已在其他地方更改，请重新加载后再保存。","Settings changed elsewhere. Reload before saving.","設定が外部で変更されました。保存前に再読み込みしてください。","다른 곳에서 설정이 변경되었습니다. 저장하기 전에 다시 불러오세요.";
    ConfigFailed:"无法写入用户配置，请检查文件权限。","Cannot save settings. Check file permissions.","設定を保存できません。ファイルの権限を確認してください。","설정을 저장할 수 없습니다. 파일 권한을 확인하세요.";
    RecentFailed:"无法保存最近项目","Could not save recent projects","最近のプロジェクトを保存できません","최근 프로젝트를 저장할 수 없습니다";
    ModelHint:"打开项目后即可选择模型并配置服务商。","Open a project to select a model and configure a provider.","モデル選択とプロバイダー設定にはプロジェクトを開いてください。","프로젝트를 열어 모델을 선택하고 제공업체를 설정하세요.";
    Open:"打开项目","Open project","プロジェクトを開く","프로젝트 열기";
    Choose:"选择一个项目","Choose a project","プロジェクトを選択","프로젝트 선택";
    ProjectRequired:"选择项目后即可输入消息","Open a project to type a message","プロジェクトを開くとメッセージを入力できます","프로젝트를 열면 메시지를 입력할 수 있습니다";
    ChooseHint:"选择你信任的文件夹，Oven 将在其中读取文件、执行命令和保存变更。","Choose a trusted folder. Oven can read files, run commands and save changes there.","信頼できるフォルダを選択してください。Oven はその中でファイルの読み取り、コマンドの実行、変更の保存を行えます。","신뢰하는 폴더를 선택하세요. Oven은 해당 폴더에서 파일을 읽고 명령을 실행하며 변경 사항을 저장할 수 있습니다.";
    Conversation:"对话","Conversation","会話","대화";
    New:"新建对话","New chat","新しいチャット","새 채팅";
    PinChat:"置顶对话","Pin chat","チャットを固定","채팅 고정";
    UnpinChat:"取消置顶","Unpin chat","固定を解除","고정 해제";
    DeleteChat:"删除对话","Delete chat","チャットを削除","채팅 삭제";
    ConfirmDelete:"永久删除这条对话及其草稿？此操作无法撤销，项目文件不受影响。","Permanently delete this chat and its draft? This cannot be undone. Project files will be kept.","このチャットと下書きを完全に削除しますか？元に戻せません。プロジェクトのファイルは保持されます。","이 채팅과 초안을 영구 삭제할까요? 취소할 수 없습니다. 프로젝트 파일은 유지됩니다.";
    CancelDelete:"取消","Cancel","キャンセル","취소";
    ChatBusy:"请等对话空闲后再删除。","Wait for the chat to become idle before deleting it.","チャットの処理が終わってから削除してください。","채팅 작업이 끝난 후 삭제하세요.";
    ShowSidebar:"展开侧栏","Show sidebar","サイドバーを表示","사이드바 표시";
    HideSidebar:"收起侧栏","Hide sidebar","サイドバーを隠す","사이드바 숨기기";
    ProjectActions:"项目操作","Project actions","プロジェクト操作","프로젝트 메뉴";
    EditBranch:"在新分支中修改","Edit in a new branch","新しい分岐で編集","새 분기에서 수정";
    BranchHint:"原对话会保留。修改后的消息将作为草稿打开，不会自动发送。","The original chat stays intact. Your edit opens as an unsent draft.","元のチャットは残ります。編集内容は下書きとして開き、自動送信されません。","원래 채팅은 유지됩니다. 수정한 메시지는 자동으로 전송되지 않고 초안으로 열립니다.";
    CreateBranch:"创建分支","Create branch","分岐を作成","분기 만들기";
    ChatActions:"对话操作","Chat actions","チャット操作","채팅 메뉴";
    RemoveImage:"移除图片","Remove image","画像を削除","이미지 제거";
    NoModels:"暂无可用模型。请配置服务商，或直接输入模型 ID。","Configure a provider or enter a model ID to get started.","プロバイダーを設定するか、モデル ID を入力してください。","제공업체를 설정하거나 모델 ID를 입력하세요.";
    NoModelMatch:"没有匹配的模型。仍可输入完整的模型 ID 切换。","No matching models. You can still enter a full model ID to switch.","該当するモデルがありません。完全なモデル ID を入力して切り替えられます。","일치하는 모델이 없습니다. 전체 모델 ID를 입력해 전환할 수 있습니다.";
    Projects:"项目","Projects","プロジェクト","프로젝트";

    SearchLabel:"搜索","Search","検索","검색";
    Search:"搜索项目或对话","Search projects and chats","プロジェクトや会話を検索","프로젝트 및 채팅 검색";
    NoMatch:"未找到匹配的项目或对话","No matching projects or chats","該当する項目がありません","검색 결과 없음";
    Opening:"正在打开项目…","Opening project…","プロジェクトを開いています…","프로젝트 여는 중…";
    NoDirectory:"项目目录不可用","Project folder is unavailable","プロジェクトフォルダを利用できません","프로젝트 폴더를 사용할 수 없습니다";
    NoStore:"未找到会话存储目录","Session storage is unavailable","会話の保存先が見つかりません","채팅 저장소를 찾을 수 없습니다";
    Closed:"会话已关闭","Session closed","セッション終了","세션 종료됨";
    Expired:"请求已失效，请检查当前状态","This request is no longer active.","このリクエストは期限切れです。","만료된 요청입니다.";
    SaveFailed:"无法保存语言偏好","Could not save your language preference","言語設定を保存できません","언어 설정을 저장할 수 없습니다";
    Providers:"选择服务商","Choose a provider","プロバイダーを選択","제공업체 선택";
    CustomProvider:"自定义服务商","Custom provider","カスタムプロバイダー","사용자 지정 제공업체";
    CustomHint:"使用兼容 OpenAI 的服务地址","Use an OpenAI-compatible endpoint","OpenAI 互換の接続先を使用","OpenAI 호환 주소 사용";
    ProxyHint:"需要兼容 OpenAI 的代理地址","Requires an OpenAI-compatible proxy","OpenAI 互換プロキシが必要です","OpenAI 호환 프록시 필요";
    Configured:"已配置","Configured","設定済み","설정됨";
    Protocol:"接口协议","API protocol","API プロトコル","API 프로토콜";
    ModelId:"模型 ID","Model ID","モデル ID","모델 ID";
    Optional:"可选","Optional","任意","선택 사항";
    WindowLimit:"上下文窗口（tokens）","Context window (tokens)","コンテキスト長（トークン）","컨텍스트 크기(토큰)";
    OutputLimit:"最大输出（tokens）","Max output (tokens)","最大出力（トークン）","최대 출력(토큰)";
    ReservedProvider:"这是内置服务商的名称，请返回列表选择，或使用其他名称。","Choose this built-in provider from the list or use a different name.","組み込みプロバイダーを一覧から選ぶか、別の名前を指定してください。","목록에서 기본 제공업체를 선택하거나 다른 이름을 사용하세요.";
    InvalidModel:"请输入此服务商的模型 ID，不要包含空格。","Enter a model ID for this provider without spaces.","スペースを含まないモデル ID を入力してください。","공백 없이 모델 ID를 입력하세요.";
    InvalidLimits:"Token 限制必须为正整数，最大输出不能超过上下文窗口。","Token limits must be positive integers. Output cannot exceed the context window.","トークン上限は正の整数で、最大出力はコンテキスト長以下にしてください。","토큰 한도는 양의 정수여야 하며 최대 출력은 컨텍스트 크기를 초과할 수 없습니다.";
    SaveModel:"保存并使用","Save and use","保存して使用","저장 후 사용";
    SavedDefaults:"留空的模型和地址沿用已保存的配置。","Blank model and URL fields keep saved values.","モデルと URL は空欄にすると保存済みの値を使用します。","모델과 URL을 비워 두면 저장된 값을 사용합니다.";
    BaseUrl:"服务地址","Base URL","ベース URL","기본 URL";
    SetupHint:"保存到 Oven 用户配置，供桌面端和命令行使用。","Saved to your Oven configuration for desktop and CLI.","デスクトップと CLI で共有する Oven 設定に保存します。","데스크톱과 CLI가 공유하는 Oven 설정에 저장합니다.";
    Provider:"例如 my-proxy","e.g. my-proxy","例：my-proxy","예: my-proxy";
    ApiCredential:"API Key","API key","API キー","API 키";
    Endpoint:"https://…/v1","https://…/v1","https://…/v1","https://…/v1";
    InvalidProvider:"请填写服务商名称，不能包含空格、/、: 或 =。","Enter a provider name without spaces, /, : or =.","スペース、/、:、= を含まないプロバイダー名を入力してください。","공백, /, :, = 없이 제공업체 이름을 입력하세요.";
    InvalidCredential:"请填写 API Key，不能包含空格。","Enter an API key without spaces.","スペースを含まない API キーを入力してください。","공백 없이 API 키를 입력하세요.";
    InvalidUrl:"请填写有效的 HTTP 或 HTTPS 服务地址，不能包含查询参数或片段。","Enter a valid HTTP or HTTPS base URL without a query or fragment.","クエリやフラグメントを含まない有効な HTTP または HTTPS URL を入力してください。","쿼리나 프래그먼트가 없는 유효한 HTTP 또는 HTTPS 주소를 입력하세요.";
    Connecting:"正在连接模型服务…","Connecting to provider…","プロバイダーに接続中…","제공업체에 연결 중…";
    WaitForTurn:"本轮结束后可保存","Save when the turn finishes","ターン終了後に保存できます","턴 종료 후 저장 가능";
    Save:"保存配置","Save settings","設定を保存","설정 저장";
    Settings:"模型设置","Model settings","モデル設定","모델 설정";
    Models:"选择模型","Select a model","モデルを選択","모델 선택";
    Switch:"使用输入的 ID","Use typed ID","入力した ID を使用","입력한 ID 사용";
    Configure:"添加模型","Add model","モデルを追加","모델 추가";
    GoBack:"返回","Back","戻る","뒤로";
    Back:"返回对话","Back to chat","会話に戻る","채팅으로 돌아가기";
    Dismiss:"关闭","Dismiss","閉じる","닫기";
    Restore:"恢复输入","Restore draft","下書きを復元","초안 복원";
    TraceEvent:"事件","Event","イベント","이벤트";
    TraceStart:"起点","Start","開始","시작";
    TraceDuration:"耗时","Duration","所要時間","소요 시간";
    TraceTitle:"执行时间线","Execution timeline","実行タイムライン","실행 타임라인";
    TraceEmpty:"当前对话暂无记录。请在本轮结束后重新加载。","No traces for this chat. Reload after the turn ends.","この会話の記録はまだありません。ターン終了後に再読み込みしてください。","채팅 기록이 없습니다. 턴 종료 후 다시 불러오세요.";
    ByModel:"按模型","By model","モデル別","모델별";
    ByTask:"按任务","By task","タスク別","작업별";
    TraceLoading:"正在读取执行记录…","Loading traces…","実行記録を読み込み中…","실행 기록 불러오는 중…";
    TracePartial:"部分记录不完整","Some records are incomplete","一部の記録が不完全です","일부 기록이 불완전합니다";
    TraceOlder:"上一次","Older","前へ","이전";
    TraceNewer:"下一次","Newer","次へ","다음";
    Task:"任务","Task","タスク","작업";
    UnknownCost:"费用未知","Cost unknown","費用不明","비용 알 수 없음";
    EstimatedCost:"预估","Est.","推定","추정";
    TraceTurn:"对话轮次","Turn","ターン","턴";
    TraceModel:"模型请求","Model","モデル要求","모델 요청";
    TraceRejected:"已拒绝","Rejected","拒否済み","거부됨";
    TracePending:"本次运行暂无已结束的步骤","No finished steps in this run yet","完了したステップはまだありません","완료된 단계 없음";
    GitDiff:"Git 差异","Git diff","Git 差分","Git 차이";
    GitScope:"当前项目中已跟踪文件相对 HEAD 的所有变更，包含其他人的修改。","All tracked changes under this folder since HEAD, including edits outside this chat.","このフォルダで追跡中のファイルの HEAD からの全変更です。この会話以外の編集も含みます。","이 폴더에서 추적 중인 파일의 HEAD 이후 모든 변경 사항입니다. 채팅 외부의 수정도 포함합니다.";
    GitLoading:"正在读取 Git 差异…","Reading Git diff…","Git 差分を読み込み中…","Git 차이 불러오는 중…";
    Changes:"文件变更","Changes","ファイルの変更","파일 변경 사항";
    NoChanges:"暂无文件变更","No changes yet","変更はまだありません","변경 사항 없음";
    Edit:"修改","Edit","編集","수정";
    NoDetail:"无详细内容","No details","詳細なし","세부 정보 없음";
    ChangesHint:"文件写入、编辑和失败原因会按路径汇总。","Writes, edits and failures appear here, grouped by path.","書き込み、編集、失敗の理由をパスごとに表示します。","경로별로 쓰기, 수정 및 실패 이유를 표시합니다.";
    Start:"轻量设计，天生就快。","Lightweight by design. Fast by default.","軽量設計。はじめから高速。","가볍게 설계하고, 처음부터 빠르게.";
    StartHint:"选择一种工作方式，或直接输入任务。","Choose how to work, or type a task below.","作業方法を選ぶか、下にタスクを入力してください。","작업 방식을 선택하거나 아래에 작업을 입력하세요.";
    AgentHelp:"直接执行任务，可修改文件和运行命令。","Work directly, edit files and run commands.","ファイル編集やコマンド実行を含む作業を進めます。","파일을 수정하고 명령을 실행하며 작업합니다.";
    PlanHelp:"分解任务并跟踪进度，也可修改文件和运行命令。","Plan and track steps. Can also edit files and run commands.","手順を整理し進捗を追跡します。編集やコマンド実行も可能です。","단계를 계획하고 추적합니다. 파일 수정과 명령 실행도 가능합니다.";
    AskHelp:"阅读项目并回答问题。运行命令前需你批准。","Read and explain the project. Commands require approval.","プロジェクトを読み解きます。コマンド実行には承認が必要です。","프로젝트를 읽고 설명합니다. 명령 실행에는 승인이 필요합니다.";
    Draft:"描述任务，输入 @ 引用项目文件…","Describe a task or type @ to mention a project file…","タスクを入力、@ でプロジェクトのファイルを参照…","작업을 입력하거나 @로 프로젝트 파일 참조…";
    ManagePlugins:"查看和管理插件","View and manage plugins","プラグインを表示・管理","플러그인 보기 및 관리";
    CommandKeys:"↑ ↓ 选择   ·   Tab 补全   ·   Esc 关闭","↑ ↓ select   ·   Tab complete   ·   Esc dismiss","↑ ↓ 選択   ·   Tab 補完   ·   Esc 閉じる","↑ ↓ 선택   ·   Tab 완성   ·   Esc 닫기";
    MentionKeys:"↑ ↓ 选择   ·   Tab / Enter 插入   ·   Esc 关闭","↑ ↓ select   ·   Tab / Enter insert   ·   Esc dismiss","↑ ↓ 選択   ·   Tab / Enter 挿入   ·   Esc 閉じる","↑ ↓ 선택   ·   Tab / Enter 삽입   ·   Esc 닫기";
    FindingFiles:"正在查找文件…","Finding files…","ファイルを検索中…","파일 찾는 중…";
    NoFiles:"没有匹配的文件","No matching files","該当するファイルなし","일치하는 파일 없음";
    AnswerHint:"输入其他回答…","Type a different answer…","別の回答を入力…","다른 답변 입력…";
    Latest:"回到最新消息","Jump to latest","最新のメッセージへ","최신 메시지로";
    More:"加载更多","More","さらに表示","더 보기";
    Running:"执行中…","Working…","実行中…","실행 중…";
    Checklist:"任务清单","Checklist","タスク一覧","작업 목록";
    TodoDone:"已完成","Done","完了","완료";
    TodoActive:"进行中","In progress","進行中","진행 중";
    TodoPending:"待办","Pending","未着手","대기 중";
    TodoCancelled:"已取消","Cancelled","キャンセル済み","취소됨";
    Recovering:"部分流式内容缺失，轮次结束后将刷新记录","Stream interrupted. History will refresh when the turn ends.","ストリームが中断されました。ターン終了後に履歴を更新します。","스트림이 중단되었습니다. 턴 종료 후 기록을 새로고침합니다.";
    WaitingModel:"等待模型响应","Waiting for model","モデルの応答待ち","모델 응답 대기 중";
    Thought:"思考过程","Reasoning","推論過程","추론 과정";
    Thinking:"正在思考","Thinking","思考中","생각 중";
    Generating:"正在输出","Generating","生成中","생성 중";
    Stopping:"正在停止…","Stopping…","停止中…","중지 중…";
    Stop:"停止","Stop","停止","중지";
    Reject:"拒绝","Reject","拒否","거부";
    Approve:"允许本次","Allow once","今回のみ許可","한 번 허용";
    Skip:"跳过","Skip","スキップ","건너뛰기";
    Skipped:"已跳过此问题","Question skipped","質問をスキップしました","질문을 건너뛰었습니다";
    Question:"提问","Question","質問","질문";
    End:"结束","End","終了","종료";
    Continue:"继续","Continue","続ける","계속";
    Answer:"回答","Reply","回答","답변";
    Send:"发送","Send","送信","전송";
    Keys:"Enter 发送   ·   Shift + Enter 换行","Enter to send   ·   Shift + Enter for a new line","Enter で送信   ·   Shift + Enter で改行","Enter 전송   ·   Shift + Enter 줄바꿈";
    Options:"↑ ↓ 选择   ·   Enter 确认","↑ ↓ to select   ·   Enter to confirm","↑ ↓ 選択   ·   Enter 確定","↑ ↓ 선택   ·   Enter 확인";
    CopyError:"复制完整错误信息","Copy full error","エラー全文をコピー","전체 오류 복사";
    Copy:"复制","Copy","コピー","복사";
    Expand:"展开","Expand","展開","펼치기";
    Collapse:"收起","Collapse","折りたたむ","접기";
    Failed:"失败","Failed","失敗","실패";
    Stopped:"已停止","Stopped","停止済み","중지됨";
    Tool:"工具结果","Tool result","ツール結果","도구 결과";
    Waiting:"等待回答","Needs input","入力待ち","입력 대기 중";

    Retry:"重试","Retry","再試行","다시 시도";
    ProviderName:"服务商","Provider","プロバイダー","제공업체";
    NotSelected:"未选择","None selected","未選択","선택 안 함";
    ActiveModel:"当前模型","Current model","使用中のモデル","현재 모델";
    FreeAnswer:"也可以在下方输入回答","Or type your own answer below","下に回答を入力することもできます","아래에 직접 답변을 입력해도 됩니다";
    Review:"确认请求","Review request","リクエストを確認","요청 검토";
    AskQuestion:"需要你回答","Question","回答が必要です","답변 필요";
    FilterModels:"搜索或输入模型 ID","Search or enter a model ID","モデル ID を検索または入力","모델 ID 검색 또는 입력";
}

impl Locale {
    pub const ALL: [Self; 4] = [Self::Zh, Self::En, Self::Ja, Self::Ko];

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
            "ja" => Some(Self::Ja),
            "ko" => Some(Self::Ko),
            _ => None,
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh-CN",
            Self::En => "en",
            Self::Ja => "ja",
            Self::Ko => "ko",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Zh => "简体中文",
            Self::En => "English",
            Self::Ja => "日本語",
            Self::Ko => "한국어",
        }
    }
    pub fn token_usage(
        self,
        usage: oven_llm::Usage,
        window: Option<u32>,
        provider_ms: u64,
    ) -> (String, String) {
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
        let cache = usage
            .cache_read_tokens
            .map_or_else(|| "—".into(), |read| percent(read, usage.input_tokens));
        let speed = if provider_ms == 0 || usage.output_tokens == 0 {
            "—".into()
        } else {
            format!(
                "{:.1}",
                f64::from(usage.output_tokens) * 1000. / provider_ms as f64
            )
        };
        let (label, hit) = match self {
            Self::Zh => ("上下文", "缓存命中"),
            Self::En => ("Context", "Cache hit"),
            Self::Ja => ("コンテキスト", "キャッシュヒット"),
            Self::Ko => ("컨텍스트", "캐시 적중"),
        };
        let summary = format!("{label} {context}");
        let details = format!("{summary}  ·  {hit} {cache}  ·  {speed} tokens/s");
        (summary, details)
    }

    pub fn age(self, seconds: u64) -> String {
        let (n, zh, en, ja, ko) = match seconds {
            0..60 => {
                return match self {
                    Self::Zh => "刚刚",
                    Self::En => "now",
                    Self::Ja => "たった今",
                    Self::Ko => "방금",
                }
                .into();
            }
            60..3600 => (seconds / 60, "分钟", "m", "分", "분"),
            3600..86400 => (seconds / 3600, "小时", "h", "時間", "시간"),
            86400..2592000 => (seconds / 86400, "天", "d", "日", "일"),
            2592000..31536000 => (seconds / 2592000, "个月", "mo", "か月", "개월"),
            _ => (seconds / 31536000, "年", "y", "年", "년"),
        };
        format!(
            "{n}{}",
            match self {
                Self::Zh => zh,
                Self::En => en,
                Self::Ja => ja,
                Self::Ko => ko,
            }
        )
    }
    pub fn edits(self, n: usize) -> String {
        match self {
            Self::Zh => format!("{n} 次修改"),
            Self::En if n == 1 => "1 edit".into(),
            Self::En => format!("{n} edits"),
            Self::Ja => format!("変更 {n} 件"),
            Self::Ko => format!("수정 {n}건"),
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
                Locale::Ja => format!("{name} を許可しますか？\n{body}"),
                Locale::Ko => format!("{name} 실행을 허용할까요?\n{body}"),
            },
            Self::Limit(n) => match lang {
                Locale::Zh => format!("已达到 {n} 步上限，是否继续？"),
                Locale::En => format!("Reached the step limit ({n}). Continue?"),
                Locale::Ja => format!("上限の {n} ステップに達しました。続けますか？"),
                Locale::Ko => format!("단계 한도({n})에 도달했습니다. 계속할까요?"),
            },
            Self::Process(thoughts, tools, messages, failed) => {
                let mut parts = Vec::new();
                if *thoughts > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{thoughts} 段思考"),
                        Locale::En => format!("Reasoning × {thoughts}"),
                        Locale::Ja => format!("推論 {thoughts} 件"),
                        Locale::Ko => format!("추론 {thoughts}회"),
                    });
                }
                if *tools > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{tools} 次工具调用"),
                        Locale::En => format!("Tool calls × {tools}"),
                        Locale::Ja => format!("ツール呼び出し {tools} 回"),
                        Locale::Ko => format!("도구 호출 {tools}회"),
                    });
                }
                if *messages > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{messages} 条消息"),
                        Locale::En => format!("Messages × {messages}"),
                        Locale::Ja => format!("メッセージ {messages} 件"),
                        Locale::Ko => format!("메시지 {messages}개"),
                    });
                }
                if *failed > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{failed} 次失败"),
                        Locale::En => format!("{failed} failed"),
                        Locale::Ja => format!("失敗 {failed} 件"),
                        Locale::Ko => format!("실패 {failed}회"),
                    });
                }
                parts.join(" · ")
            }
            Self::Step(n, stage) => match lang {
                Locale::Zh => format!("第 {n} 步 · {}", lang.get(*stage)),
                Locale::En => format!("Step {n} · {}", lang.get(*stage)),
                Locale::Ja => format!("ステップ {n} · {}", lang.get(*stage)),
                Locale::Ko => format!("단계 {n} · {}", lang.get(*stage)),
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
            cache_read_tokens: Some(50),
            reasoning_tokens: 8,
        };
        assert_eq!(
            Locale::Zh.token_usage(usage, Some(400), 500).1,
            "上下文 25%  ·  缓存命中 62.5%  ·  40.0 tokens/s"
        );
        assert_eq!(
            Locale::En.token_usage(usage, None, 0).1,
            "Context —  ·  Cache hit 62.5%  ·  — tokens/s"
        );
        assert!(
            Locale::En
                .token_usage(usage, Some(200000), 500)
                .0
                .contains("<0.1%")
        );
        assert_eq!(
            Locale::Zh.token_usage(Default::default(), Some(8192), 0).1,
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
        for lang in Locale::ALL {
            assert_eq!(Locale::parse(lang.code()), Some(lang));
        }
        assert_eq!(Locale::parse("ja_JP.UTF-8"), Some(Locale::Ja));
        assert_eq!(Locale::parse("KO-kr"), Some(Locale::Ko));
        assert_eq!(Locale::parse("de-DE"), None);
        let caption = Caption::Approval("example".into(), "用户文本".into());
        assert_eq!(caption.render(Locale::En), "Allow example?\n用户文本");
        assert_eq!(
            caption.render(Locale::Ja),
            "example を許可しますか？\n用户文本"
        );
        assert_eq!(
            caption.render(Locale::Ko),
            "example 실행을 허용할까요?\n用户文本"
        );
        assert_eq!(Locale::En.edits(1), "1 edit");
        assert_eq!(Locale::En.edits(3), "3 edits");
    }
}
