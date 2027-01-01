//! Compile-time multilingual catalog. Only the presentation layer resolves text.
use oven_errors::{Code, Language};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    Zh,
    En,
    Ja,
    Ko,
}
impl gpui::Global for Locale {}
impl From<Locale> for Language {
    fn from(locale: Locale) -> Self {
        match locale {
            Locale::Zh => Self::Zh,
            Locale::En => Self::En,
            Locale::Ja => Self::Ja,
            Locale::Ko => Self::Ko,
        }
    }
}

macro_rules! catalog {
    (@shared [$($shared:ident),*] $($key:ident: $zh:literal, $en:literal, $ja:literal, $ko:literal;)+) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq)]
        pub enum Key { $($shared,)* $($key,)+ }
        impl Key {
            pub fn error_code(self) -> Option<Code> {
                match self {
                    $(Self::$shared => Some(Code::$shared),)*
                    _ => None,
                }
            }
        }
        impl From<Code> for Key {
            fn from(code: Code) -> Self {
                match code {
                    $(Code::$shared => Self::$shared,)*
                    Code::Unknown => Self::RequestFailed,
                }
            }
        }
        impl Locale {
            pub fn get(self,key:Key)->&'static str{
                match key {
                    $(Key::$shared => Code::$shared.text(self.into()),)*
                    $(Key::$key => match self {
                        Self::Zh => $zh, Self::En => $en, Self::Ja => $ja, Self::Ko => $ko,
                    },)+
                }
            }
        }
        #[cfg(test)]
        #[test]
        fn catalog_has_no_empty_strings(){
            for key in [$(Key::$shared,)* $(Key::$key,)+] {
                for lang in Locale::ALL {assert!(!lang.get(key).trim().is_empty());}
            }
        }
    }
}

catalog! {
    @shared [SessionClosing, TaskCancelled, IterationLimit, OutputLimitInvalid, ImageContextFull, ConfigSaveFailed, SessionSaveFailed,
        SessionElsewhere, CredentialMissing, ReplyEmpty, ReplyCutOff,
        ImageMissing, FileMissing, FolderMissing, FileOpenFailed, FolderOpenFailed, AttachmentMissing,
        NoDirectory, NoStore, OriginalMissing, FileSaveFailed, SaveDenied,
        NoteSaveFailed, NoteChanged, ReadDenied, FolderDenied, AccessDenied,
        StorageFull, OperationTimedOut, ServiceBusy, RequestTimeout, RegularFileOnly,
        ImageCountLimit, ImageSizeLimit, ImageTotalLimit, ImageDimensions, ImageFormat,
        AttachmentFailed, NoteNeedsSummary, NoteSummaryLimit, NoteBodyLimit, MessageTooLong,
        BranchMissing, InvalidConfig, ModelUnavailable, ShortcutLoad, CredentialRejected,
        ServiceUnreachable, ConnectionLost, SessionLocked, UnsupportedRecord, InvalidSession,
        InvalidTrace, ProjectUnknown, SessionOpenFailed, HistoryFailed, RenameFailed,
        TraceFailed, RequestFailed, NoteImportFailed, VisionUnavailable, SessionFull,
        AgentBusy]
    WelcomeOven:"欢迎使用 Oven","Welcome to Oven","Oven へようこそ","Oven에 오신 것을 환영합니다";
    GuideIntro:"连接模型并打开工作区，即可开始首个任务","Oven is a task console. Connect a model and open a workspace to start your first task.","Oven はタスク管理コンソールです。モデルに接続し、ワークスペースを開いて最初のタスクを始めましょう。","Oven은 작업 관리 콘솔입니다. 모델을 연결하고 작업 공간을 열어 첫 작업을 시작하세요.";
    BeginSetup:"开始设置","Get started","設定を始める","설정 시작";
    RestartGuide:"打开设置向导","Open setup guide","セットアップガイドを開く","설정 가이드 열기";
    Later:"稍后设置","Set up later","あとで設定","나중에 설정";
    ConnectModel:"连接模型","Connect a model","モデルを接続","모델 연결";
    ChooseWorkspace:"选择工作区","Choose a workspace","ワークスペースを選択","작업 공간 선택";
    GuideProvider:"请选择签发 API 密钥的服务商，也可以使用自定义接口","Choose the provider that issued your API key or use a custom endpoint.","API キーの発行元を選ぶか、独自のエンドポイントを使います。","API 키를 발급한 제공업체를 선택하거나 직접 엔드포인트를 설정하세요.";
    GuideVerify:"验证时会向服务商发送一条请求，可能产生少量费用","Verification sends a short request to your provider and may incur a small charge.","接続確認のため短いリクエストを送信します。少額の料金が発生する場合があります。","확인을 위해 짧은 요청을 보냅니다. 소액의 요금이 부과될 수 있습니다.";
    VerifySave:"验证并保存","Verify and save","確認して保存","확인 후 저장";
    VerifyFailed:"无法连接模型，请检查网络、API 密钥、模型 ID 和服务地址后再试","Connection failed. Check your network, API key, model ID and endpoint, then retry.","接続できません。ネットワーク、API キー、モデル ID、接続先を確認して再試行してください。","연결에 실패했습니다. 네트워크, API 키, 모델 ID와 엔드포인트를 확인하고 다시 시도하세요.";
    DropFolder:"请拖入一个工作区文件夹","Drop a single workspace folder here","ワークスペースフォルダーを 1 つドロップしてください","작업 공간 폴더 하나를 여기에 놓으세요";
    OrDropFolder:"或将工作区文件夹拖到这里","or drop a workspace folder here","またはワークスペースフォルダーをここにドロップ","또는 작업 공간 폴더를 여기에 놓으세요";
    ModelReady:"已配置模型","Model configured","モデル設定済み","모델 설정 완료";
    Workbench:"工作台","Workbench","ワークベンチ","작업대";
    OpenTool:"打开工具","Open a tool","ツールを開く","도구 열기";
    MaximizeTool:"最大化工作台","Maximize workbench","ワークベンチを最大化","작업대 최대화";
    RestoreTool:"还原工作台","Restore workbench","元に戻す","작업대 복원";
    ResizeTool:"调整工作台宽度","Resize workbench","幅を調整","작업대 너비 조절";
    CloseTab:"关闭标签页","Close tab","タブを閉じる","탭 닫기";
    Explorer:"文件","Files","ファイル","파일";
    Terminal:"终端","Terminal","ターミナル","터미널";
    Browser:"浏览器","Browser","ブラウザ","브라우저";
    Integrations:"集成","Integrations","連携","통합";
    BrowserHint:"这些设置适用于所有桌面会话。您可以随时在浏览器中暂停控制","Applies to all desktop sessions. You can pause agent access in the browser at any time.","すべてのデスクトップセッションに適用されます。ブラウザでいつでも操作を一時停止できます。","모든 데스크톱 세션에 적용됩니다. 브라우저에서 언제든지 제어를 일시 중지할 수 있습니다.";
    BrowserUse:"允许智能体使用浏览器","Allow browser control","ブラウザ操作を許可","브라우저 제어 허용";
    BrowserUseHint:"智能体可请求读取和操作工作台中的网页。关闭后仍可手动浏览","Let the agent request control of the built-in browser. You can always browse manually.","エージェントがワークベンチのブラウザ操作を要求できます。オフでも手動で閲覧できます。","에이전트가 작업대 브라우저에 접근을 요청할 수 있습니다. 꺼도 직접 탐색할 수 있습니다.";
    BrowserScreenshots:"页面截图","Screenshots","スクリーンショット","스크린샷";
    BrowserScreenshotsHint:"每次向视觉模型发送页面可见区域的截图前，都会请您确认","Ask before sending each screenshot of the visible page to a vision model.","表示領域を視覚モデルに送信する前に毎回確認します。","화면을 비전 모델로 전송할 때마다 확인합니다.";
    BrowserFiles:"文件上传和下载","Uploads and downloads","アップロードとダウンロード","파일 업로드 및 다운로드";
    BrowserFilesHint:"在系统对话框中选择要上传的文件或下载位置","Use the system file picker to choose what to upload and where to save downloads.","システムダイアログでファイルと保存先を選択します。","시스템 대화상자에서 파일과 저장 위치를 직접 선택합니다.";
    BrowserDiagnostics:"调试信息","Diagnostics","診断情報","진단 정보";
    BrowserDiagnosticsHint:"允许读取控制台消息和资源请求耗时。这些信息可能包含隐私数据","Let the agent read console messages and resource timings. These may contain private data.","コンソールとリソースの読み込み時間を共有します。個人情報が含まれる場合があります。","콘솔 메시지와 리소스 요청 시간을 공유합니다. 개인정보가 포함될 수 있습니다.";
    BrowserRead:"智能体可多次读取当前页面的文字和样式。页面跳转或刷新后，读取权限失效。是否允许？","Allow the agent to read text and styles repeatedly until this page reloads or changes?","移動または再読み込みまで、このページの本文とスタイルの繰り返し読み取りを許可しますか？","페이지를 이동하거나 새로 고칠 때까지 텍스트와 스타일을 반복해서 읽도록 허용할까요?";
    BrowserReadDiagnostics:"智能体可多次读取当前页面的文字、样式、控制台消息和资源请求耗时，其中可能包含隐私信息。页面跳转或刷新后，读取权限失效。确定允许？","The agent can repeatedly read text, styles, console messages and request timings until this page reloads or changes. These may contain private data. Allow access?","移動または再読み込みまで、本文、スタイル、コンソールメッセージ、通信時間を繰り返し読み取れます。個人情報を含む可能性があります。許可しますか？","페이지를 이동하거나 새로 고칠 때까지 텍스트, 스타일, 콘솔 메시지와 요청 시간을 반복해서 읽을 수 있습니다. 개인정보가 포함될 수 있습니다. 허용할까요?";
    BrowserAllowRead:"允许读取此页","Allow reading this page","このページの読み取りを許可","이 페이지 읽기 허용";
    BrowserSendCapture:"发送截图","Send screenshot","スクリーンショットを送信","스크린샷 전송";
    BrowserCapture:"截图可能包含隐私信息。确定将页面可见区域的截图发送给模型？","Send this viewport to the model? It may contain private data.","画面をモデルに送信しますか？個人情報が含まれる場合があります。","이 화면을 모델로 전송할까요? 개인정보가 포함될 수 있습니다.";
    BrowserConfirm:"是否允许智能体执行此浏览器操作？","Allow this browser action?","このブラウザ操作を許可しますか？","이 브라우저 작업을 허용할까요?";
    BrowserPause:"暂停控制","Pause agent","操作を一時停止","제어 일시중지";
    BrowserResume:"恢复控制","Resume agent","操作を再開","제어 재개";
    BrowserActive:"操作中","Acting","操作中","작업 중";
    BrowserAllowSite:"允许在此站连续操作","Allow on this site","このサイトで続けて許可","이 사이트에서 계속 허용";
    BrowserSiteHint:"智能体可在当前标签页的同源页面上读取内容、跳转、点击、填写和提交表单。切换标签页、隐藏浏览器或按 Esc 即可结束授权。","Site access lets the agent read, navigate, click, fill and submit forms on this origin in this tab. Switch tabs, hide the browser or press Esc to end access.","このタブの同一オリジンで読み取り、移動、クリック、フォーム入力・送信を許可します。タブ切替、ブラウザの非表示、Esc で終了します。","이 탭의 같은 출처에서 읽기, 이동, 클릭, 양식 입력 및 제출을 허용합니다. 탭 전환, 브라우저 숨기기 또는 Esc로 종료합니다.";
    BrowserGranted:"连续授权中","Site access","サイト許可中","연속 허용 중";
    BrowserInterrupt:"中断操作","Interrupt","中断","중단";
    BrowserBlank:"新标签页","New tab","新しいタブ","새 탭";
    BrowserNew:"新建网页标签","New browser tab","新しいブラウザタブ","새 브라우저 탭";
    WebAddress:"输入网址","Enter a URL","URL を入力","URL 입력";
    WebGo:"访问","Go","移動","이동";
    ExternalBrowser:"在系统浏览器中打开","Open in browser","ブラウザで開く","브라우저에서 열기";
    InvalidAddress:"请输入 HTTP 或 HTTPS 网址","Enter an HTTP or HTTPS URL","HTTP または HTTPS の URL を入力","HTTP 또는 HTTPS URL을 입력하세요";
    EmptyFolder:"此文件夹下没有可显示的文件","No files to show in this folder","このフォルダーに表示できるファイルはありません","이 폴더에 표시할 파일이 없습니다";
    TextFilesOnly:"请选择 UTF-8 编码的文本文件","Only UTF-8 text files are supported.","UTF-8 のテキストファイルのみ開けます。","UTF-8 텍스트 파일만 지원합니다.";
    FileTooLarge:"文件过大，请选择不超过 256 KiB 的文件","This editor supports files up to 256 KiB.","編集できるファイルは 256 KiB までです。","256 KiB 이하의 파일만 편집할 수 있습니다.";
    FileReadOnly:"文件为只读，请先复制编辑内容，再检查写入权限","This file is read-only. Changes could not be saved.","読み取り専用のため保存できません。","읽기 전용 파일이라 저장할 수 없습니다.";
    FileConflict:"磁盘上的文件已更改。请先复制编辑内容，再重新打开文件","The file changed on disk. Copy your edits before closing and reopening it.","ディスク上のファイルが変更されました。編集内容をコピーしてからファイルを開き直してください。","디스크의 파일이 변경되었습니다. 편집 내용을 복사한 후 파일을 닫고 다시 여세요.";
    CopyEdits:"复制编辑内容","Copy edits","編集内容をコピー","편집 내용 복사";
    SavingFile:"正在保存...","Saving…","保存中…","저장 중…";
    FileContents:"文件内容","File contents","ファイルの内容","파일 내용";
    DiscardEdits:"放弃更改","Discard edits","変更を破棄","변경 삭제";
    UnsentMessage:"未发送的消息","Unsent message","未送信のメッセージ","보내지 않은 메시지";
    UnsavedForm:"未保存的表单","Unsaved form","未保存のフォーム","저장하지 않은 양식";
    DraftSaveFailed:"未能保存草稿","Could not save draft","下書きを保存できませんでした","초안을 저장하지 못했습니다";
    DraftLoadFailed:"无法读取原草稿，当前输入不会自动保存。请先复制内容，再清空输入框重试。","Couldn’t read the saved draft. New edits won’t be saved automatically. Copy them and clear the composer to retry.","元の下書きを読み込めません。新しい入力は自動保存されません。内容をコピーし、入力欄を空にして再試行してください。","기존 초안을 읽을 수 없습니다. 새 입력은 자동 저장되지 않습니다. 내용을 복사하고 입력란을 비운 뒤 다시 시도하세요.";
    UnsavedEdits:"有未保存的更改","Unsaved edits","未保存の変更","저장하지 않은 변경 사항";
    NoTasks:"暂无任务","No tasks yet","タスクはありません","작업 없음";
    NoTasksHint:"智能体创建清单后，可在这里查看本次会话的任务进度。","When the agent creates a checklist in this session, you can track its progress here.","このセッションでエージェントがタスク一覧を作成すると、ここで進捗を確認できます。","이 세션에서 에이전트가 작업 목록을 만들면 여기에서 진행 상황을 확인할 수 있습니다.";
    ToolOutput:"工具输出","Tool output","ツール出力","도구 출력";
    InsertCommand:"填入空白草稿","Insert into empty draft","空の下書きに挿入","빈 초안에 삽입";
    ShellExited:"终端会话已结束","Shell exited","シェルが終了しました","셸 종료됨";
    RestartShell:"重新启动终端","Restart terminal","ターミナルを再起動","터미널 다시 시작";
    MenuFile:"文件","File","ファイル","파일";
    MenuEdit:"编辑","Edit","編集","편집";
    MenuView:"显示","View","表示","보기";
    MenuSession:"会话","Session","セッション","세션";
    MenuWindow:"窗口","Window","ウインドウ","윈도우";
    MenuHelp:"帮助","Help","ヘルプ","도움말";
    MenuUpdates:"检查更新…","Check for Updates…","アップデートを確認…","업데이트 확인…";
    MenuServices:"服务","Services","サービス","서비스";
    MenuHide:"隐藏 Oven","Hide Oven","Oven を非表示","Oven 가리기";
    MenuHideOthers:"隐藏其他","Hide Others","ほかを非表示","기타 가리기";
    MenuShowAll:"全部显示","Show All","すべてを表示","모두 보기";
    MenuShowOven:"显示 Oven","Show Oven","Oven を表示","Oven 표시";
    MenuQuit:"退出 Oven","Quit Oven","Oven を終了","Oven 종료";
    LocalProtocolMismatch:"本机 Oven 服务协议不兼容","Incompatible local Oven service protocol","ローカルの Oven サービスとプロトコルが一致しません","로컬 Oven 서비스 프로토콜이 호환되지 않습니다";
    LocalProtocol:"后台服务","Background service","バックグラウンドサービス","백그라운드 서비스";
    RequiredProtocol:"桌面端需要","Desktop requires","デスクトップに必要なバージョン","데스크톱에 필요한 버전";
    LocalServiceBusy:"服务正忙，已拒绝停止。请勿强制结束进程。","The service is busy and refused to stop. Do not force it to quit.","サービスは使用中のため停止を拒否しました。強制終了しないでください。","서비스가 사용 중이어서 중지를 거부했습니다. 강제로 종료하지 마세요.";
    DevelopmentServiceStatus:"当前是开发版。请用开发版 CLI 的完整路径运行 oven server-status，切勿使用默认安装的正式版 CLI。","This is a development build. Run oven server-status with the full path to the development CLI. Avoid the installed release CLI.","開発版です。開発版 CLI のフルパスで oven server-status を実行してください。インストール済みの正式版 CLI は使わないでください。","개발판입니다. 개발판 CLI의 전체 경로로 oven server-status를 실행하세요. 설치된 정식판 CLI는 사용하지 마세요.";
    ReleaseServiceStatus:"当前是正式版。请用正式版 CLI 运行 oven server-status 查看状态。","This is a release build. Run oven server-status with the release CLI to check the service.","正式版です。正式版 CLI で oven server-status を実行し、状態を確認してください。","정식판입니다. 정식판 CLI에서 oven server-status를 실행해 상태를 확인하세요.";
    LocalServiceStop:"等待任务结束，退出同一渠道的其他 Oven 客户端。如果服务仍在运行，仅用与该服务渠道和协议匹配的 CLI 执行 oven stop-server。统一桌面端和 CLI 版本后重试。","Wait for tasks to finish and quit other Oven clients on this channel. If the service is still running, run oven stop-server only with a CLI matching its channel and protocol. Use matching Desktop and CLI versions, then retry.","タスクの完了を待ち、同じ種類の他の Oven クライアントを終了します。サービスが稼働中なら、種類とプロトコルが一致する CLI でのみ oven stop-server を実行します。デスクトップと CLI のバージョンを揃えて再試行してください。","작업이 끝난 후 같은 채널의 다른 Oven 클라이언트를 종료하세요. 서비스가 계속 실행 중이면 해당 채널과 프로토콜이 일치하는 CLI에서만 oven stop-server를 실행하세요. 데스크톱과 CLI 버전을 맞춘 뒤 다시 시도하세요.";
    LocalServiceRetryFailed:"仍无法连接到本机 Oven 服务","Could not reconnect to the local Oven service","ローカルの Oven サービスに再接続できません","로컬 Oven 서비스에 다시 연결할 수 없습니다";
    LocalServiceConnecting:"正在连接…","Connecting…","接続中…","연결 중…";
    PauseScheduling:"退出会停止空闲的后台服务，定时任务将暂停到下次打开 Oven。要让定时任务继续运行，请直接关闭窗口。\n\n确认后不再询问。","Quitting stops the idle server and pauses schedules until you reopen Oven. To keep schedules running, close the window.\n\nOnce you confirm, Oven won’t ask again.","終了すると、待機中のサーバーが停止し、次に Oven を開くまで定期実行が一時停止します。定期実行を続けるには、ウィンドウを閉じてください。\n\n確認後は次回から表示されません。","종료하면 유휴 서버가 중지되고 Oven을 다시 열 때까지 예약 작업이 일시 중지됩니다. 예약 작업을 계속하려면 창만 닫으세요.\n\n확인하면 다시 묻지 않습니다.";
    FinishBeforeStop:"请先保存修改、处理待审批请求并等待任务完成，再停止服务。","Save your edits, respond to pending requests and finish active tasks before stopping the server.","変更を保存し、保留中のリクエストに回答してから、タスクの完了を待ってサーバーを停止してください。","변경 사항을 저장하고 대기 중인 요청에 응답한 후 작업이 완료되면 서버를 중지하세요.";
    StopServerFailed:"无法确认后台服务已停止。请等待任务完成，退出所有 Oven 客户端，再用对应版本运行 oven stop-server。","Could not confirm that the server stopped. Finish active tasks, quit all Oven clients and run oven stop-server from the matching installation.","サーバーの停止を確認できませんでした。タスクの完了を待ち、すべての Oven クライアントを終了してから、該当バージョンの oven stop-server を実行してください。","서버 중지를 확인할 수 없습니다. 작업을 완료하고 모든 Oven 클라이언트를 종료한 후 해당 버전의 oven stop-server를 실행하세요.";
    MenuRecent:"打开最近工作区","Open Recent","最近のワークスペース","최근 작업 공간";
    MenuExplorer:"在资源管理器中显示工作区","Show Workspace in File Explorer","エクスプローラーで表示","파일 탐색기에서 보기";
    MenuFinder:"在访达中显示工作区","Reveal Workspace in Finder","Finder でワークスペースを表示","Finder에서 작업 공간 보기";
    MenuTerminal:"在终端中打开","Open in Terminal","ターミナルで開く","터미널에서 열기";
    MenuClose:"关闭窗口","Close Window","ウインドウを閉じる","윈도우 닫기";
    MenuUndo:"撤销","Undo","取り消す","실행 취소";
    MenuRedo:"重做","Redo","やり直す","실행 복귀";
    MenuSelectAll:"全选","Select All","すべてを選択","모두 선택";
    MenuEmoji:"表情与符号","Emoji & Symbols","絵文字と記号","이모티콘 및 기호";
    MenuFull:"进入全屏幕","Enter Full Screen","フルスクリーンにする","전체 화면 시작";
    MenuExitFull:"退出全屏幕","Exit Full Screen","フルスクリーンを解除","전체 화면 종료";
    RenameSession:"重命名会话","Rename Session","セッション名を変更","세션 이름 변경";
    RenameHint:"标题保存在会话中，留空可恢复原标题","Saved with the session. Leave blank to restore the original title.","タイトルはセッションに保存されます。空欄にすると元のタイトルに戻ります。","제목은 세션에 저장됩니다. 원래 제목으로 되돌리려면 비워 두세요.";
    MenuMode:"会话模式","Mode","モード","모드";
    MenuMinimize:"最小化","Minimize","最小化","최소화";
    MenuZoom:"缩放","Zoom","拡大／縮小","확대/축소";
    MenuMaximize:"最大化","Maximize","最大化","최대화";
    MenuRestoreWindow:"还原","Restore","元のサイズに戻す","이전 크기로 복원";
    MenuFront:"前置全部窗口","Bring All to Front","すべてを手前に移動","모두 앞으로 가져오기";
    MenuDocs:"Oven 使用指南","Oven Help","Oven ヘルプ","Oven 도움말";
    MenuReleases:"版本说明","Release Notes","リリースノート","릴리스 노트";
    MenuIssue:"反馈问题…","Report an Issue…","問題を報告…","문제 신고…";
    AddAttachment:"添加附件","Attach files","ファイルを添付","파일 첨부";
    WorkspaceInUse:"请先在其他窗口或终端关闭正在写入的会话，再回到这里逐一打开只读会话，然后重试","Close the writing window or terminal, then switch back to the read-only session and retry.","書き込み中のウィンドウまたは端末を閉じ、読み取り専用のセッションに戻ってから再試行してください。","작성 중인 창이나 터미널을 닫고 읽기 전용 세션으로 돌아와 다시 시도하세요.";
    Plugins:"插件","Plugins","プラグイン","플러그인";
    NoPlugins:"此工作区没有插件","No plugins in this workspace","このワークスペースにはプラグインがありません","현재 작업 공간에 플러그인이 없습니다";
    Outline:"会话目录","Session outline","セッションの目次","세션 목차";
    ResizeSession:"拖动调整会话宽度","Drag to resize session","ドラッグしてセッションの幅を調整","드래그하여 세션 너비 조절";
    PluginApprovalHint:"在会话中输入 /plugins inspect <插件 ID> 查看源码和权限。启用后，Oven 会在本机保存对此版本的授权","Review the source and permissions before enabling a plugin. Approval applies to this version on this device.","有効にする前にソースと権限を確認してください。このバージョンの承認は端末に保存されます。","사용하기 전에 소스와 권한을 확인하세요. 이 버전의 승인은 이 기기에 저장됩니다.";
    PluginRevocationHint:"如有其他已打开的客户端，请在其中运行 /plugins reload 以应用更改。","Run /plugins reload in other open clients to apply this change.","ほかの起動中のクライアントには /plugins reload で反映されます。","이미 열려 있는 다른 클라이언트에서는 /plugins reload 를 실행해야 적용됩니다.";
    ConfirmPluginOff:"停用后将撤销本机对此版本的授权。确定停用？","Disabling this plugin revokes local approval for this version. Disable it?","このバージョンの端末上の承認を取り消します。無効にしますか？","이 버전에 대한 로컬 승인이 취소됩니다. 플러그인을 사용 중지할까요?";
    EnablePlugin:"批准并启用","Approve and enable","承認して有効にする","승인 후 사용";
    DisablePlugin:"停用","Disable","無効にする","사용 중지";
    InspectPlugin:"查看插件","Inspect","プラグインを確認","플러그인 확인";
    Trace:"执行记录","Trace","実行履歴","실행 기록";
    Effort:"推理强度","Reasoning","推論の強度","추론 강도";
    ModelSwitched:"已切换模型","Model switched to","モデルを切り替えました","모델 변경 완료";
    ModeSwitched:"已切换到 {} 模式","Switched to {} mode","{} モードに切り替えました","{} 모드로 전환했습니다";
    PlanningEnabled:"已开启计划模式","Planning enabled","プランモードをオンにしました","계획 모드를 켰습니다";
    PlanningDisabled:"已关闭计划模式","Planning disabled","プランモードをオフにしました","계획 모드를 껐습니다";
    AskRestrictedOn:"已开启 Ask 模式限制","Ask restrictions enabled","Ask モードの制限をオンにしました","Ask 모드 제한을 켰습니다";
    AskRestrictedOff:"已关闭 Ask 模式限制","Ask restrictions disabled","Ask モードの制限をオフにしました","Ask 모드 제한을 껐습니다";
    PluginsRefreshed:"插件已刷新","Plugins refreshed","プラグインを更新しました","플러그인 목록을 새로 고쳤습니다";
    PluginUpdates:"有 {} 个插件待更新","Pending plugin updates ({})","更新待ちのプラグインが {} 件あります","플러그인 업데이트 {}개 대기 중";
    ProviderUnchanged:"服务商设置未更改","Provider settings unchanged","プロバイダー設定に変更はありません","제공업체 설정이 변경되지 않았습니다";
    ProviderUpdated:"已更新服务商设置","Provider settings updated","プロバイダー設定を更新しました","제공업체 설정을 업데이트했습니다";
    ProviderSavedAt:"已保存到 {}","Saved to {}","{} に保存しました","{}에 저장했습니다";
    ImageInput:"支持图片","Image input","画像対応","이미지 지원";
    TextOnly:"仅文本","Text only","テキストのみ","텍스트 전용";
    GenericEffort:"通用推理强度","Reasoning (generic)","推論の強度（汎用）","일반 추론 강도";
    GenericEffortHint:"模型未列出可选的推理强度。服务商可能忽略此设置或拒绝请求","The model doesn’t list supported reasoning levels. The provider may ignore this setting or reject the request.","対応する推論の強度が不明です。この設定が無視されたり、リクエストが拒否されたりすることがあります。","모델이 지원하는 추론 강도를 알 수 없습니다. 제공업체가 이 설정을 무시하거나 요청을 거부할 수 있습니다.";
    EffortDefault:"默认","Default","既定","기본값";
    EffortOn:"开启","On","オン","켜기";
    EffortOff:"关闭","Off","オフ","끄기";
    EffortMinimal:"最低","Minimal","最小","최소";
    EffortLow:"低","Low","低","낮음";
    EffortMedium:"中","Medium","中","중간";
    EffortHigh:"高","High","高","높음";
    EffortExtra:"极高","Extra high","非常に高い","매우 높음";
    EffortMax:"最高","Max","最大","최대";
    UseModel:"使用此模型","Use model","このモデルを使用","이 모델 사용";
    ModelDetails:"查看模型和推理强度","Model details and reasoning","モデルの詳細と推論の強度","모델 세부 정보 및 추론 강도";
    BackToModels:"返回模型列表","Back to models","モデル一覧に戻る","모델 목록으로 돌아가기";
    ConnectProvider:"配置服务商","Set up provider","プロバイダーを設定","제공업체 설정";
    UnverifiedEffort:"推理强度（未验证）","Reasoning (unverified)","推論の強度（未確認）","추론 강도(미확인)";
    NoteStart:"还没有工作区记忆。可导入工作区指令或参考资料","No notes yet. Import instructions or reference material for this workspace.","ワークスペースメモはまだありません。指示や参考資料を取り込めます。","작업 공간 메모가 없습니다. 작업 공간 지침이나 참고 자료를 가져올 수 있습니다.";
    Image:"图片","Image","画像","이미지";
    ViewImage:"查看","View","表示","보기";
    RemoteImageBlocked:"当前权限不允许加载远程图片","Current permissions block remote images.","現在の権限では外部画像を読み込めません。","현재 권한으로는 원격 이미지를 불러올 수 없습니다.";
    ReportPreview:"预览","Preview","プレビュー","미리보기";
    ReportSource:"源码","Source","ソース","소스";
    ReportUnsupported:"此文件不符合离线报告格式。请查看源码或随附的图片。","This file isn't an offline report. View the source or the accompanying image.","オフラインレポートの形式ではありません。ソースまたは添付画像を確認してください。","오프라인 보고서 형식이 아닙니다. 소스나 첨부 이미지를 확인하세요.";
    ReportUnavailable:"此设备无法预览报告。请查看源码或随附的图片。","Report preview is unavailable on this device. View the source or the accompanying image.","この環境ではプレビューできません。ソースまたは添付画像を確認してください。","이 기기에서 보고서를 미리 볼 수 없습니다. 소스나 첨부 이미지를 확인하세요.";
    PreviousImage:"上一张","Previous image","前の画像","이전 이미지";
    NextImage:"下一张","Next image","次の画像","다음 이미지";
    EnlargeImage:"放大","Zoom in","拡大","확대";
    ShrinkImage:"缩小","Zoom out","縮小","축소";
    ResetImage:"重置缩放和位置","Reset zoom and position","倍率と位置をリセット","확대/축소 및 위치 초기화";
    ClosePreview:"关闭图片预览","Close image preview","画像プレビューを閉じる","이미지 미리보기 닫기";
    Importing:"正在添加附件...","Adding attachments…","ファイルを添付中…","첨부 파일 추가 중…";
    Cut:"剪切","Cut","切り取り","잘라내기";
    Paste:"粘贴","Paste","貼り付け","붙여넣기";
    Fork:"从这里创建分支","Branch from here","ここから分岐","여기서 분기";
    DeleteWorkspace:"删除此工作区的全部会话","Delete all workspace sessions","ワークスペースのすべてのセッションを削除","작업 공간 세션 삭제";
    PauseWorkspaceTasks:"删除前将暂停 {n} 个定时任务，并保留任务配置。","Scheduled tasks to pause before deletion: {n}. Their settings will be kept.","削除前に定期タスク {n} 件を一時停止し、設定を保持します。","삭제 전에 예약 작업 {n}개를 일시 중지하고 설정을 유지합니다.";
    WorkspaceDeleteDetail:"将永久删除此工作区的全部会话、分支、草稿、会话附件和执行记录。此工作区将从“最近工作区”中移除，文件和记忆会保留。","All sessions, branches, drafts, attachments and traces will be permanently deleted. The workspace leaves Recents. Its files and memory will be kept.","全セッション、分岐、下書き、添付ファイル、実行記録を完全に削除し、最近の一覧から除きます。ファイルとメモは保持されます。","모든 세션, 분기, 초안, 첨부 파일과 실행 기록을 영구 삭제하고 최근 목록에서 제거합니다. 파일과 메모는 유지됩니다.";
    HiddenSessionsIncluded:"删除范围包括筛选后隐藏的会话。","This includes sessions hidden by the filter.","絞り込みで非表示のセッションも削除されます。","필터로 숨긴 세션도 삭제됩니다.";
    ConfirmWorkspace:"确定删除全部会话？","Delete all workspace sessions?","すべてのセッションを削除しますか？","모든 세션을 삭제할까요?";
    WorkedFor:"用时","Worked for","所要時間","소요 시간";
    Activity:"处理过程","Activity","処理履歴","작업 내역";
    Preferences:"设置","Settings","設定","설정";
    Memory:"工作区记忆","Workspace memory","ワークスペースメモ","작업 공간 메모";
    NoteInstruction:"导入工作区指令","Import instructions","指示をインポート","지침 가져오기";
    NoteReference:"导入参考资料","Import reference","資料をインポート","참고 자료 가져오기";
    NotePreference:"偏好与指令","Preferences and instructions","設定と指示","환경설정 및 지침";
    NoteFact:"工作区信息与资料","Workspace details and references","ワークスペース情報と資料","작업 공간 정보 및 자료";
    NoteReview:"保存前请核对来源和内容。摘要最多 120 个字符，正文最多 4,000 个字符","Check the source and content before saving. Notes can be up to 4,000 characters.","保存前に出典と本文を確認してください。本文は4,000文字以内です。","저장하기 전에 출처와 본문을 확인하세요. 본문은 4,000자까지 입력할 수 있습니다.";
    CompactNotes:"压缩会话并提取记忆","Summarize and extract notes","セッションを要約してメモを抽出","세션 요약 및 메모 추출";
    ContextCompacted:"上下文已压缩","Context compacted","コンテキストを圧縮しました","컨텍스트 압축됨";
    EarlierMessages:"更早的消息","Earlier messages","以前のメッセージ","이전 메시지";
    NewerMessages:"较新的消息","Newer messages","新しいメッセージ","이후 메시지";
    ArchiveFailed:"无法读取压缩前的消息","Couldn’t load earlier messages","以前のメッセージを読み込めません","이전 메시지를 불러올 수 없습니다";
    Compacting:"正在压缩上下文...","Compacting context…","コンテキストを圧縮中…","컨텍스트 압축 중…";
    ConfirmCompact:"使用当前模型生成摘要可能产生费用。压缩前的消息可在当前会话中回看，后续对话将使用摘要。已核实的信息可能存入工作区记忆。确定继续？","Summarizing this session with the current model may incur charges. You’ll continue in this session using the summary. Earlier messages remain available to read. Oven may save verified details to workspace memory.","現在のモデルを呼び出すため、料金が発生する場合があります。同じセッションで要約から会話を続けます。過去のメッセージも読み返せます。確認済みの事実がワークスペースメモに保存される場合があります。","현재 모델을 호출하므로 비용이 발생할 수 있습니다. 같은 세션에서 요약을 바탕으로 대화를 이어갑니다. 이전 메시지도 다시 볼 수 있습니다. 확인된 작업 공간 정보는 작업 공간 메모에 저장될 수 있습니다.";
    CodeChanged:"相关代码已改动。请核对这条记忆，更新内容或标记为过期。","The code has changed. Update this note or mark it as outdated.","関連するコードが変わりました。メモを更新するか、古い情報としてマークしてください。","관련 코드가 변경되었습니다. 메모를 수정하거나 오래된 정보로 표시하세요.";
    CodeMatches:"关联文件与记录的版本一致。","Referenced files match the recorded revision.","関連ファイルは記録済みのバージョンと一致します。","관련 파일이 기록된 버전과 일치합니다.";
    CodeUnknown:"无法核对关联版本，请手动检查。","Could not compare the recorded revision. Review it manually.","バージョンを照合できません。手動で確認してください。","버전을 비교할 수 없습니다. 직접 확인하세요.";
    NoteAll:"全部","All","すべて","전체";
    NoteCurrent:"有效","Current","有効","유효";
    NoteSearch:"搜索 ID、摘要、正文或来源","Search notes by ID, summary, text, or source","ID、要約、本文、出典を検索","ID, 요약, 본문 또는 출처 검색";
    NoteSummary:"摘要","Summary","要約","요약";
    NoteBody:"正文","Note","本文","본문";
    NoteSave:"保存","Save","保存","저장";
    NoteEmpty:"没有匹配的工作区记忆","No matching notes","該当するメモがありません","일치하는 메모 없음";
    NoteBusy:"正在处理工作区记忆...","Updating workspace notes…","メモを更新中…","메모 업데이트 중…";
    NoteSource:"来源","Source","出典","출처";
    NoteOld:"已过期","Outdated","古い情報","오래된 정보";
    NoteExpire:"标记为过期","Mark as outdated","古い情報としてマーク","오래된 정보로 표시";
    NoteConfirm:"保存并标记为过期","Save and mark as outdated","保存して古い情報としてマーク","저장하고 오래된 정보로 표시";
    About:"关于 Oven","About Oven","Oven について","Oven 정보";
    Slogan:"轻量设计，天生就快。","Lightweight by design. Fast by default.","軽量設計。はじめから高速。","가볍게 설계하고, 처음부터 빠르게.";
    Version:"版本","Version","バージョン","버전";
    AutoDownloadUpdates:"自动下载更新","Automatically download updates","アップデートを自動ダウンロード","업데이트 자동 다운로드";
    AutoDownloadUpdatesHint:"后台检查并下载新版本，点击侧边栏图标后确认安装。","Oven downloads updates in the background. Click the sidebar icon to install them.","バックグラウンドで確認・ダウンロードし、サイドバーのアイコンからインストールします。","백그라운드에서 확인하고 다운로드합니다. 사이드바 아이콘을 눌러 설치하세요.";
    CheckingUpdates:"正在检查更新...","Checking for updates…","アップデートを確認中…","업데이트 확인 중…";
    UpToDate:"已是最新版本","Up to date","最新バージョンです","최신 버전입니다";
    UpdateCheckFailed:"无法检查更新，请稍后重试","Update check failed","確認に失敗しました","업데이트 확인 실패";
    DownloadUpdate:"下载更新","Download update","アップデートをダウンロード","업데이트 다운로드";
    NoPackage:"暂无适用的安装包","No compatible package","対応パッケージがありません","호환 패키지 없음";
    DownloadingUpdate:"正在下载更新...","Downloading update","ダウンロード中","업데이트 다운로드 중";
    DownloadFailed:"无法下载或验证更新，请稍后重试","Download or verification failed","ダウンロードまたは検証に失敗しました","다운로드 또는 검증 실패";
    UpdateReady:"更新已下载","Update downloaded","ダウンロード完了","업데이트 다운로드 완료";
    SaveBeforeUpdate:"请先保存修改，再安装更新并重启。","Save your edits before restarting to update.","編集を保存してから再起動して更新してください。","편집 내용을 저장한 후 다시 시작하여 업데이트하세요.";
    FinishBeforeUpdate:"请先等待任务完成，处理待审批请求，再安装更新。","Finish active tasks and respond to pending requests before updating.","実行中のタスクを完了し、保留中のリクエストに回答してから更新してください。","작업을 완료하고 대기 중인 요청에 응답한 후 업데이트하세요.";
    RestartDetail:"请先退出其他 Oven 终端。确定安装更新并重启 Oven？","Close other Oven terminals first. Install the update and restart Oven now?","他の Oven ターミナルを終了してください。今すぐ更新して Oven を再起動しますか？","다른 Oven 터미널을 종료하세요. 지금 업데이트를 설치하고 Oven을 다시 시작할까요?";
    RestartUpdate:"安装并重启","Restart and update","再起動して更新","다시 시작하여 업데이트";
    InstallingUpdate:"正在准备安装...","Preparing to install…","インストールの準備中…","설치 준비 중…";
    InstallFailed:"无法启动安装程序，请重试","Could not start installation","インストールを開始できません","설치를 시작할 수 없음";
    Website:"官方网站","Website","公式サイト","공식 웹사이트";
    Shortcuts:"快捷键","Shortcuts","ショートカットキー","키보드 단축키";
    ShortcutNewline:"换行","New line","改行","줄 바꿈";
    ShortcutSearch:"搜索操作或按键","Search by action or shortcut","操作またはキーを検索","작업 또는 키 검색";
    ShortcutModified:"仅已修改","Modified","変更済みのみ","변경된 항목만";
    ShortcutReset:"恢复默认","Reset","リセット","초기화";
    ShortcutAll:"全部重置","Reset all","すべてリセット","모두 초기화";
    ShortcutRecord:"请按下组合键，按 Esc 取消","Press a shortcut or Esc to cancel","キーを押してください。Esc でキャンセル","키를 누르세요. Esc로 취소";
    ShortcutFind:"按键查找","Find by key","キーで検索","키로 찾기";
    ShortcutNone:"未绑定","Not set","未割り当て","할당 안 됨";
    ShortcutTaken:"已用于","Used by","使用中","사용 중";
    ShortcutInvalid:"此组合不可用，请换一个","That shortcut isn’t available. Try another.","このキーは使用できません","사용할 수 없는 키입니다";
    ShortcutReplace:"替换","Replace","置換","바꾸기";
    ShortcutSwap:"交换","Swap","入れ替え","교환";
    ShortcutDesktop:"桌面端","Desktop","デスクトップ","데스크톱";
    ShortcutTui:"在 TUI 中输入 /reload-keys 或重启后生效","To apply changes, run /reload-keys in the TUI or restart it.","TUI で /reload-keys を実行するか、再起動してください","TUI에서 /reload-keys 실행 또는 다시 시작";
    ShortcutBackup:"备份并重置","Back up and reset","バックアップしてリセット","백업 및 초기화";
    ShortcutRecover:"这会备份原文件并恢复默认键位。若文件无法解析，桌面端和 TUI 都会重置。","Back up the file and restore defaults. Invalid TOML requires resetting both clients.","バックアップして既定値に戻します。TOML が破損している場合は両方の設定をリセットします。","파일을 백업하고 초기화합니다. TOML 오류 시 두 클라이언트 모두 초기화됩니다.";
    ShortcutSelection:"选中文本","Selected text","選択したテキスト","선택한 텍스트";
    ShortcutReserved:"退出、审批和文本编辑等保留键不可修改","Shortcuts for quitting, approvals, and standard editing are reserved.","終了、承認、基本編集のキーは予約済みです","종료, 승인, 기본 편집 키는 예약되어 있습니다";
    ShortcutAdd:"添加快捷键","Add shortcut","ショートカットを追加","단축키 추가";
    ShortcutEdit:"修改快捷键","Edit shortcut","ショートカットを編集","단축키 편집";
    ShortcutAgain:"重新录入","Record again","もう一度入力","다시 입력";
    ShortcutRemove:"移除此快捷键","Remove shortcut","ショートカットを削除","단축키 삭제";
    ShortcutDefault:"默认","Default","既定","기본값";
    ShortcutCompact:"紧凑输入框","Compact draft","コンパクト入力欄","기본 입력창";
    ShortcutExpanded:"展开输入框","Expanded draft","拡大入力欄","확장 입력창";
    ShortcutNext:"下一个标签页","Next tab","次のタブ","다음 탭";
    ShortcutPrevious:"上一个标签页","Previous tab","前のタブ","이전 탭";
    ShortcutPreview:"预览图片","Preview image","画像をプレビュー","이미지 미리 보기";
    ShortcutPaste:"粘贴图片","Paste image","画像を貼り付け","이미지 붙여넣기";
    ShortcutSummary:"展开或收起上下文摘要","Toggle context summary","コンテキストの要約を開閉","컨텍스트 요약 펼치기 또는 접기";
    ShortcutPlugin:"填入插件操作","Fill plugin action","プラグイン操作を入力","플러그인 작업 입력";
    ShortcutMode:"切换模式","Cycle modes","モード切替","모드 전환";
    ShortcutSidebar:"切换工作区侧栏","Toggle workspace sidebar","ワークスペースのサイドバーを切り替え","작업 공간 사이드바 전환";
    ShortcutAlso:"同时将 Enter 改为换行","Also use Enter for a new line","Enter で改行する","Enter로 줄 바꿈";
    ShortcutResetConfirm:"此客户端的快捷键将全部恢复默认设置。确定重置？","Reset all shortcuts for the selected app?","このクライアントの全キーをリセットしますか？","이 클라이언트의 단축키를 모두 초기화할까요?";
    ShortcutSaved:"已保存","Saved","保存済み","저장됨";
    DiskUsage:"磁盘占用","Disk usage","ディスク使用量","디스크 사용량";
    StorageSessions:"会话和附件","Chats & attachments","会話と添付ファイル","대화 및 첨부 파일";
    StorageDatabase:"数据库和索引","Databases & indexes","データベースと索引","데이터베이스 및 색인";
    StorageExtensions:"记忆和扩展","Memory & extensions","メモと拡張機能","메모 및 확장 기능";
    StorageCache:"缓存","Cache","キャッシュ","캐시";
    StorageLogs:"日志","Logs","ログ","로그";
    StorageConfig:"配置","Configuration","設定","설정";
    StorageCli:"命令行工具","Command-line tools","コマンドラインツール","명령줄 도구";
    StorageDisposable:"模型目录缓存和旧日志","Model catalog cache & old logs","モデル一覧のキャッシュと古いログ","모델 목록 캐시 및 이전 로그";
    StorageRuns:"已结束的临时执行记录","Completed temporary runs","終了した一時実行の履歴","완료된 임시 실행 기록";
    StorageCacheWarning:"将删除模型目录缓存和已轮转的日志。当前日志、更新包和会话将保留。","Delete the cached model catalog and rotated logs? Current logs, updates and chats will be kept.","モデル一覧のキャッシュと古いログを削除しますか？ 現在のログ、更新ファイル、会話は残ります。","모델 목록 캐시와 이전 로그를 삭제할까요? 현재 로그, 업데이트 및 대화는 유지됩니다.";
    StorageRunsWarning:"将永久删除已结束的临时执行记录，用量统计也会移除对应数据。会话及其执行记录将保留。","Permanently delete completed temporary runs? Their usage will disappear from reports. Chats and their traces will be kept.","終了した一時実行の履歴を完全に削除しますか？ 使用量の集計からも除外されます。会話とその実行履歴は残ります。","완료된 임시 실행 기록을 영구 삭제할까요? 사용량 통계에서도 제외됩니다. 대화와 해당 실행 기록은 유지됩니다.";
    StorageReclaimable:"可清理","Reclaimable space","削除可能","정리 가능";
    StorageCleanup:"清理","Clean up","削除","정리";
    StorageScanning:"正在统计磁盘占用…","Calculating disk usage…","ディスク使用量を計算中…","디스크 사용량 계산 중…";
    StorageCleaning:"正在清理…","Cleaning up…","削除中…","정리 중…";
    StorageRemoved:"已删除","Removed","削除済み","삭제됨";
    StorageFailed:"无法读取 Oven 数据目录，请检查权限后重试","Can’t read the Oven data folder. Check permissions and try again.","Oven のデータフォルダーを読み取れません。権限を確認して再試行してください。","Oven 데이터 폴더를 읽을 수 없습니다. 권한을 확인하고 다시 시도하세요.";
    StoragePartial:"部分文件无法读取，统计不完整","Some files couldn’t be read. Totals may be incomplete.","一部のファイルを読み取れないため、合計は不完全です。","일부 파일을 읽을 수 없어 합계에서 제외했습니다.";
    StorageSkipped:"部分文件已更改、正在使用或无法删除","Some files changed, were in use, or couldn’t be deleted.","一部のファイルは変更済み、使用中、または削除できません。","일부 파일이 변경되었거나 사용 중이거나 삭제할 수 없습니다.";
    SettingsApp:"应用","App","アプリ","앱";
    SettingsAgent:"智能体","Agent","エージェント","에이전트";
    ModelsAndProviders:"模型与服务商","Models & providers","モデルとプロバイダー","모델 및 제공업체";
    ExecutionPermissions:"运行与权限","Limits & permissions","実行と権限","실행 및 권한";
    SearchFonts:"搜索字体","Search fonts","フォントを検索","글꼴 검색";
    NoFonts:"未找到匹配的字体","No matching fonts","一致するフォントはありません","일치하는 글꼴 없음";
    SearchSettings:"搜索设置","Search settings","設定を検索","설정 검색";
    ClearSettingsSearch:"清除设置搜索","Clear search","検索をクリア","설정 검색 지우기";
    NoSettings:"未找到匹配的设置","No matching settings","一致する設定はありません","일치하는 설정 없음";
    StartupGroup:"启动与会话","Startup","起動とセッション","시작 및 세션";
    InterfaceGroup:"界面与外观","Appearance","画面と外観","인터페이스 및 테마";
    MessageGroup:"消息显示","Messages","メッセージ表示","메시지 표시";
    Brightness:"明暗模式","Color mode","外観モード","화면 모드";
    PermissionMenu:"模式与权限","Mode and permissions","モードと権限","모드 및 권한";
    PermissionMore:"更多权限设置","More permission settings","その他の権限設定","추가 권한 설정";
    ProjectEnvironment:"项目运行环境","Project environment","プロジェクトの実行環境","프로젝트 실행 환경";
    ProjectHint:"选择此目录的运行方式。Oven 会记住选择，已有权限限制仍然有效。","Choose how to work in this folder. Oven remembers your choice and keeps existing restrictions.","このフォルダの実行方法を選んでください。選択は保存され、既存の制限も引き続き適用されます。","이 폴더의 실행 방식을 선택하세요. Oven은 선택을 기억하며 기존 제한은 유지됩니다.";
    ProjectSandbox:"沙箱","Sandbox","サンドボックス","샌드박스";
    ProjectFilesOnly:"仅编辑文件","Files Only","ファイルのみ","파일만 편집";
    ProjectFilesHint:"仅可读写项目内的普通文件，不能运行命令或通过工具联网。","Read and edit ordinary project files. No commands or network tools.","プロジェクト内の通常のファイルを読み書きできます。コマンド実行や通信ツールは使えません。","프로젝트의 일반 파일만 읽고 수정합니다. 명령 실행과 네트워크 도구는 사용할 수 없습니다.";
    ProjectUnsupported:"当前系统不支持命令沙箱。对于你信任的项目，可以选择本机运行。Oven 会记住此目录的选择。","This system does not support the command sandbox. Choose Native only for projects you trust. Oven remembers your choice for this folder.","このシステムではコマンドの隔離に対応していません。信頼できるプロジェクトではネイティブを選べます。選択はこのフォルダに保存されます。","이 시스템은 명령 샌드박스를 지원하지 않습니다. 신뢰하는 프로젝트에서만 네이티브를 선택하세요. 이 폴더의 선택은 저장됩니다.";
    ProjectProbeFailed:"命令沙箱检查失败。可以选择受限编辑，修复后再切回沙箱。","The sandbox check failed. Choose Limited or switch back to Sandbox after repair.","コマンドの隔離チェックに失敗しました。制限付き編集を選び、修復後にサンドボックスに戻せます。","명령 샌드박스 검사에 실패했습니다. 제한된 편집을 사용하고 복구 후 샌드박스로 전환하세요.";
    ProjectUseNative:"信任此项目并在本机运行","Trust project and run natively","信頼してネイティブで実行","프로젝트 신뢰 및 네이티브 실행";
    ProjectWait:"请等此项目的任务完成后再切换运行环境。","Wait for tasks in this project to finish before switching environments.","このプロジェクトのタスクが完了してから実行環境を変更してください。","이 프로젝트의 작업이 끝나면 실행 환경을 전환하세요.";
    ProjectApply:"切换后会自动重连当前会话，保留草稿。撤销选择后，下次打开会再次询问。","Switching reconnects this conversation and keeps your draft. Forget the choice to be asked again on the next open.","変更すると下書きを残して会話に再接続します。選択を解除すると次回また確認します。","변경하면 초안을 유지한 채 이 대화에 다시 연결합니다. 선택을 취소하면 다음에 다시 묻습니다.";
    PermissionUnsupported:"当前系统不支持命令沙箱，仍可编辑项目文件。","This system cannot isolate commands. You can still edit project files.","このシステムではコマンドを隔離できません。プロジェクトのファイルは編集できます。","이 시스템은 명령 샌드박스를 지원하지 않습니다. 프로젝트 파일은 계속 편집할 수 있습니다.";
    PermissionProbePending:"正在检查命令沙箱。即使沙箱不可用，仍可使用文件工具。","Checking the command sandbox. File tools work even if isolation is unavailable.","コマンドの隔離を確認しています。隔離できなくてもファイル操作は可能です。","명령 샌드박스를 확인 중입니다. 격리할 수 없어도 파일 도구는 사용할 수 있습니다.";
    PermissionRepair:"命令沙箱检查失败，仍可使用文件工具。修复环境并重启 Oven 服务后会重新检查。","The sandbox check failed. File tools still work. Oven will check again after you repair the environment and restart the server.","隔離チェックに失敗しました。ファイル操作は可能です。環境を修復してサーバーを再起動すると再確認します。","샌드박스 검사에 실패했습니다. 파일 도구는 계속 사용할 수 있습니다. 환경 복구 후 서버를 다시 시작하면 재확인합니다.";
    PermissionSandboxPowerShell:"容器 UI 关闭时 PowerShell 初始化失败 (0xC0000142)。如要允许容器 UI，请设置 OVEN_MXC_WINDOWS_CONTAINER_UI=1 后重启 Oven 服务。","PowerShell failed with container UI off (0xC0000142). To allow container UI, set OVEN_MXC_WINDOWS_CONTAINER_UI=1 and restart the Oven server.","コンテナー UI が無効で PowerShell の起動に失敗しました (0xC0000142)。許可する場合は OVEN_MXC_WINDOWS_CONTAINER_UI=1 を設定し、Oven サーバーを再起動してください。","컨테이너 UI가 꺼진 상태에서 PowerShell 시작에 실패했습니다 (0xC0000142). 허용하려면 OVEN_MXC_WINDOWS_CONTAINER_UI=1 설정 후 Oven 서버를 다시 시작하세요.";
    PermissionSandboxPsec:"当前 Windows 缺少沙箱所需的 PSEC 隔离能力。仍可使用文件工具。","Windows lacks the required PSEC isolation features. File tools still work.","Windows に必要な PSEC 分離機能がありません。ファイル操作は可能です。","Windows에 필요한 PSEC 격리 기능이 없습니다. 파일 도구는 계속 사용할 수 있습니다.";
    PermissionSandboxLoopback:"系统拒绝了 Bubblewrap 的回环网络设置。仍可使用文件工具。","The host denied Bubblewrap loopback setup. File tools still work.","Bubblewrap のループバック設定が拒否されました。ファイル操作は可能です。","시스템이 Bubblewrap 루프백 설정을 거부했습니다. 파일 도구는 계속 사용할 수 있습니다.";
    PermissionSandboxDenied:"系统拒绝了沙箱检查。请检查 Oven 服务的系统权限。","The host denied the sandbox check. Review the Oven server’s system permissions.","サンドボックス検査が拒否されました。Oven サーバーのシステム権限を確認してください。","시스템이 샌드박스 검사를 거부했습니다. Oven 서버의 시스템 권한을 확인하세요.";
    PermissionSandboxListener:"Oven 无法监听本地回环端口来验证网络隔离。请检查服务的本地网络权限。","Oven could not open a loopback listener to verify isolation. Check local socket permissions.","分離の確認に必要なローカルポートを開けませんでした。ネットワーク権限を確認してください。","격리 확인에 필요한 로컬 포트를 열 수 없습니다. 로컬 네트워크 권한을 확인하세요.";
    ProjectLimited:"受限编辑","Limited","制限付き編集","제한된 편집";
    ProjectLimitedHint:"可读写项目文件。权限设置允许时，每条命令都需你批准后才会在本机执行。","Read and edit project files. If policy permits, each command needs your approval to run on this computer.","プロジェクト内のファイルを読み書きできます。設定で許可されている場合も、コマンドは毎回承認後にこの端末で実行します。","프로젝트 파일을 읽고 편집합니다. 정책상 허용되더라도 각 명령은 승인 후 이 컴퓨터에서 실행됩니다.";
    ProjectReviewCommands:"受限编辑，命令逐条确认","Limited · Review each command","制限付き編集・毎回確認","제한된 편집 · 명령마다 승인";
    ProjectReviewBlocked:"可读写项目文件。命令审批已禁用，请检查「设置 → 运行与权限 → 默认权限」和项目限制。","You can edit project files. Command review is disabled. Check Settings → Limits & permissions → Default permissions and project restrictions.","ファイルの編集は可能です。コマンドの承認は無効です。「設定 → 実行と権限 → 既定の権限」とプロジェクトの制限を確認してください。","프로젝트 파일을 편집할 수 있습니다. 명령 승인이 꺼져 있습니다. 설정 → 실행 및 권한 → 기본 권한과 프로젝트 제한을 확인하세요.";
    ProjectSandboxHint:"隔离运行命令，限制文件与网络访问。","Run commands in isolation with restricted file and network access.","コマンドを隔離し、ファイルとネットワークへのアクセスを制限します。","명령을 격리하고 파일 및 네트워크 접근을 제한합니다.";
    ProjectReadHint:"模型可读取文件，不能写入、运行命令或通过工具联网。","The model can read files. It cannot write, run commands or use network tools.","モデルはファイルを読めます。書き込み、コマンド実行、ツールによる通信はできません。","모델은 파일을 읽을 수 있습니다. 쓰기, 명령 실행 및 도구를 통한 네트워크 접근은 차단됩니다.";
    ProjectNative:"本机","Native","ネイティブ","네이티브";
    ProjectCurrent:"当前会话","Current session","現在のセッション","현재 세션";
    PermissionNative:"本机环境中的命令以你的用户身份运行，可访问文件、凭据和网络。可在项目运行环境中更改或撤销此目录的选择。","Native commands run as you and can access files, credentials and the network. Change or revoke this folder's choice in Project environment.","ネイティブのコマンドはユーザー権限でファイル、認証情報、ネットワークにアクセスできます。プロジェクトの実行環境でフォルダの選択を変更または取り消せます。","네이티브 명령은 사용자 권한으로 파일, 자격 증명과 네트워크에 접근할 수 있습니다. 프로젝트 실행 환경에서 폴더의 선택을 변경하거나 철회하세요.";
    PermissionNativeAsk:"本机环境下，Ask 的每条命令都需审批。批准后命令可访问你的文件、凭据和网络。文件工具无法写入。","Native Ask requires approval for each command. Approved commands can access your files, credentials and network. File tools cannot write.","ネイティブの Ask はコマンドごとに承認が必要です。承認されたコマンドはファイル、認証情報、ネットワークにアクセスできます。ファイルツールは書き込めません。","네이티브 Ask는 명령마다 승인이 필요합니다. 승인한 명령은 파일, 자격 증명과 네트워크에 접근할 수 있습니다. 파일 도구로는 쓸 수 없습니다.";
    PermissionSessionSandbox:"仅收紧当前会话。要撤销目录的本机授权，请更改项目运行环境。","Limits this session only. Revoke Native for this folder in Project environment.","このセッションのみ制限します。フォルダのネイティブ許可はプロジェクトの実行環境で取り消せます。","현재 세션만 제한합니다. 폴더의 네이티브 권한은 프로젝트 실행 환경에서 철회하세요.";
    PermissionFollow:"跟随项目","Use project choice","プロジェクトに従う","프로젝트 선택 따르기";
    PermissionFollowHint:"仅在已明确授权的目录中允许本机环境。旧版工作区设置本身不会授信。","Only explicitly trusted folders can use Native. A legacy Workspace setting alone grants no trust.","明示的に信頼したフォルダのみネイティブを使用できます。従来のワークスペース設定だけでは許可されません。","명시적으로 신뢰한 폴더만 네이티브를 사용할 수 있습니다. 기존 작업 공간 설정만으로는 신뢰가 부여되지 않습니다.";
    PermissionSandbox:"启动时强制沙箱","Require sandbox at startup","起動時にサンドボックスを必須にする","시작 시 샌드박스 필수";
    PermissionSandboxHint:"已信任的项目也以沙箱或只读方式启动。关闭后仍须有目录授权才能使用本机环境。","Start even trusted projects in Sandbox or Read Only. Turning this off still requires explicit folder consent for Native.","信頼済みのプロジェクトもサンドボックスか読み取り専用で起動します。オフにしてもネイティブにはフォルダごとの許可が必要です。","신뢰한 프로젝트도 샌드박스 또는 읽기 전용으로 시작합니다. 끄더라도 네이티브는 폴더별 동의가 필요합니다.";
    ProjectNativeHint:"信任此项目，允许以你的身份在本机运行命令。","Trust this project and allow commands to run locally under your account.","このプロジェクトを信頼し、現在のユーザー権限でローカルコマンドの実行を許可します。","이 프로젝트를 신뢰하고 현재 사용자 권한으로 이 컴퓨터에서 명령을 실행하도록 허용합니다.";
    ProjectTrust:"信任此目录并在本机运行？","Trust this folder and run natively?","このフォルダを信頼してネイティブで実行しますか？","이 폴더를 신뢰하고 네이티브로 실행할까요?";
    ProjectRisk:"信任此目录后，项目中的工具和本机命令都能访问你的文件、凭据和网络。这些命令也能修改 Oven 设置。","If you trust this folder, project tools and local commands can access your files, credentials and network. These commands can also change Oven settings.","このフォルダを信頼すると、プロジェクトのツールやローカルコマンドがあなたのファイル、認証情報、ネットワークにアクセスできます。これらのコマンドは Oven の設定も変更できます。","이 폴더를 신뢰하면 프로젝트의 도구와 로컬 명령이 사용자의 파일, 자격 증명 및 네트워크에 접근할 수 있습니다. 이 명령으로 Oven 설정도 변경할 수 있습니다.";
    TrustDirectory:"信任此目录","Trust this folder","このフォルダを信頼","이 폴더 신뢰";
    ProjectSaved:"已保存","Saved","保存済み","저장됨";
    ProjectReview:"查看或更改","Review or change","確認・変更","확인 또는 변경";
    ForgetEnvironment:"撤销选择","Forget choice","選択を解除","선택 취소";
    ProjectForgotten:"已撤销此目录的选择。下次打开时会再次询问。","Choice forgotten. Oven will ask again next time you open this folder.","このフォルダの選択を解除しました。次回開くときに再度確認します。","이 폴더의 선택을 취소했습니다. 다음에 열 때 다시 묻습니다.";
    ProjectStop:"项目授权已失效。只能停止任务或撤回排队消息，完成后请重新打开项目。","Project access changed. You can only stop tasks or withdraw queued messages. Reopen the project afterward.","プロジェクトの権限が変更されました。タスクの停止と送信待ちの取り消しのみ可能です。その後、プロジェクトを開き直してください。","프로젝트 권한이 변경되었습니다. 작업 중지와 대기 메시지 취소만 가능합니다. 이후 프로젝트를 다시 여세요.";
    ProjectBusy:"运行环境已更改。请等当前任务完成后重新打开项目。","The environment changed. Wait for the current task to finish, then reopen the project.","実行環境が変更されました。処理が完了してからプロジェクトを開き直してください。","실행 환경이 변경되었습니다. 현재 작업이 끝나면 프로젝트를 다시 여세요.";
    ProjectReopen:"重新打开项目以应用新选择。撤销后，下次打开会再次询问。","Reopen the project to apply a new choice. Forgetting it brings back this prompt on the next open.","新しい選択を適用するにはプロジェクトを開き直してください。解除すると次回また確認します。","새 선택을 적용하려면 프로젝트를 다시 여세요. 선택을 취소하면 다음에 다시 묻습니다.";
    ProjectTemporary:"仅本次只读打开？","Open Read Only this time?","今回のみ読み取り専用で開きますか？","이번만 읽기 전용으로 열까요?";
    ProjectUnsafe:"个人设置目录或记录无法安全访问。请检查所有者、写入权限和链接。","Oven cannot safely access the user settings folder or record. Check ownership, write access and links.","個人設定フォルダまたは記録に安全にアクセスできません。所有者、書き込み権限、リンクを確認してください。","사용자 설정 폴더 또는 기록에 안전하게 접근할 수 없습니다. 소유자, 쓰기 권한 및 링크를 확인하세요.";
    ProjectCorrupt:"无法读取已保存的项目运行环境记录。","The saved project environment record cannot be read.","保存済みの実行環境の記録を読み取れません。","저장된 프로젝트 실행 환경 기록을 읽을 수 없습니다.";
    ProjectChanged:"目录或记录已更改，或无法安全保存。请重新打开项目。","The folder or record changed, or Oven could not save it safely. Reopen the project.","フォルダや記録が変更されたか、安全に保存できませんでした。プロジェクトを開き直してください。","폴더나 기록이 변경되었거나 안전하게 저장할 수 없습니다. 프로젝트를 다시 여세요.";
    ProjectInvalid:"无法确认此项目目录的真实位置或身份。","Oven could not verify the project folder’s location or identity.","プロジェクトフォルダの場所や識別情報を確認できません。","프로젝트 폴더의 위치 또는 식별 정보를 확인할 수 없습니다.";
    ProjectOnce:"这次只读打开不会保存选择。","Opening Read Only this time will not save a choice.","今回のみ読み取り専用で開いても選択は保存されません。","이번만 읽기 전용으로 열면 선택이 저장되지 않습니다.";
    PermissionDefaults:"默认权限","Default permissions","既定の権限","기본 권한";
    PermissionDefaultHint:"保存后用于新会话。项目可以收紧限制，已打开的会话保持不变。","Saved defaults apply to new sessions only. Projects can set stricter limits.","保存後の新規セッションに適用。プロジェクトで制限が強まる場合があります。既存のセッションは変更されません。","저장 후 새 세션에 적용됩니다. 프로젝트에서 더 제한할 수 있으며 열린 세션은 변경되지 않습니다.";
    PermissionProfile:"访问范围","Access level","アクセス範囲","접근 범위";
    PermissionRead:"只读","Read Only","読み取り専用","읽기 전용";
    PermissionReadHint:"仅允许读取。本会话内无法恢复写入或执行命令。","Read files only. Writes and commands stay off for this session.","読み取りのみ。このセッション中は書き込みとコマンドを許可できません。","읽기만 허용합니다. 이 세션에서는 쓰기와 명령을 다시 켤 수 없습니다.";
    PermissionWorkspace:"工作区","Workspace","ワークスペース","작업 공간";
    PermissionWorkspaceHint:"可修改工作区普通文件，命令无法联网。","Edit ordinary workspace files. Commands have no network access.","通常のファイルを編集し、オフラインでコマンドを実行します。","일반 파일을 수정하고 오프라인으로 명령을 실행합니다.";
    PermissionFull:"完全访问","Full Access","フルアクセス","전체 접근";
    PermissionFullHint:"主 Agent 可直接运行本机命令，访问文件、凭据和网络。","The primary agent can run host commands with access to files, credentials and network.","メインエージェントがホスト上で実行し、ファイル、認証情報、ネットワークにアクセスできます。","기본 에이전트가 호스트 명령을 실행하고 파일, 자격 증명 및 네트워크에 접근할 수 있습니다.";
    PermissionFullOff:"需在「运行与权限」中允许申请，并在空闲的 Agent 模式下按需审批。","Enable requests in Limits & permissions. Requires idle Agent mode and On Request.","実行と権限で申請を許可し、待機中の Agent モードでリクエスト時に確認を選択してください。","실행 및 권한에서 요청을 허용하고 대기 중인 Agent 모드에서 요청 시 승인을 선택하세요.";
    PermissionFullOpt:"允许申请完全访问","Allow Full Access requests","フルアクセスの申請を許可","전체 접근 요청 허용";
    PermissionFullOptHint:"仅允许发起申请，每次开启仍需确认。不会作为默认权限。","Full Access always requires confirmation. It’s never granted at startup.","有効化には毎回確認が必要です。起動時には付与されません。","매번 별도 확인이 필요하며 시작 시 부여되지 않습니다.";
    PermissionHost:"允许申请单次本机执行","Allow one-time host requests","ホストでの単発実行の申請を許可","일회성 호스트 실행 요청 허용";
    PermissionHostDeny:"禁止","Off","禁止","차단";
    PermissionHostLimited:"仅受限编辑","Limited only","制限付き編集のみ","제한된 편집만";
    PermissionHostBoth:"含沙箱例外","Include Sandbox exceptions","サンドボックスの例外も許可","샌드박스 예외 포함";
    PermissionHostDefaults:"受限编辑会逐条询问。选择「含沙箱例外」后，沙箱不可用时还可手动申请本机执行。批准的命令可访问本机文件、凭据和网络。","Limited asks for each command. Including exceptions lets you request host execution manually when the sandbox is unavailable. Approved commands can access files, credentials and the network.","制限付き編集では毎回確認します。例外も許可すると、隔離できない場合にホスト実行を手動で申請できます。承認後はファイル、認証情報、ネットワークにアクセスできます。","제한된 편집에서는 명령마다 묻습니다. 예외를 포함하면 샌드박스를 사용할 수 없을 때 직접 호스트 실행을 요청할 수 있습니다. 승인된 명령은 파일, 자격 증명 및 네트워크에 접근할 수 있습니다.";
    PermissionHostHint:"仅在沙箱不可用时允许申请。每条命令需先审阅，再单次批准。","Only if the sandbox is unavailable. Review each command before approving a single run.","サンドボックスが使えない場合のみ。コマンドを確認してから1回限りの実行を承認します。","샌드박스를 사용할 수 없을 때만 요청합니다. 각 명령을 검토하고 한 번씩 승인하세요.";
    PermissionApproval:"审批策略","Approval policy","承認ポリシー","승인 정책";
    PermissionAsk:"按需审批","On Request","リクエスト時に確認","요청 시 승인";
    PermissionNever:"拒绝需审批的操作","Deny requests","申請を拒否","요청 거부";
    PermissionNeverHint:"仍允许权限范围内的免审操作。","Operations already allowed can still run.","承認不要の操作は引き続き許可されます。","승인이 필요 없는 작업은 계속 허용됩니다.";
    PermissionLocked:"启动策略已锁定","Locked at startup","起動時の制限","시작 정책으로 잠김";
    PermissionGrants:"临时授权","Temporary grants","一時的な許可","임시 권한";
    PermissionEmpty:"当前没有临时授权","No temporary grants","一時的な許可はありません","임시 권한 없음";
    PermissionRevoke:"撤销","Revoke","取り消す","취소";
    PermissionFullEnabled:"已开启完全访问 · 主 Agent 可操作本机","Full Access enabled. The primary agent can run host commands.","フルアクセス有効。メインエージェントがホストで実行できます。","전체 접근 활성화. 기본 에이전트가 호스트 명령을 실행할 수 있습니다.";
    PermissionHostEnabled:"已开启本机申请 · 请重新提出命令并逐条审批","Host review enabled. Request the command again for approval.","ホスト申請有効。もう一度コマンドを依頼して個別に承認してください。","호스트 요청 활성화. 명령을 다시 요청하고 개별 승인하세요.";
    PermissionRetry:"已清除拒绝记录，可重新提出请求","Refusals cleared. Request the operation again.","拒否履歴を消去しました。もう一度依頼してください。","거부 기록을 지웠습니다. 다시 요청하세요.";
    PermissionRevoked:"已撤销临时授权","Temporary grants revoked","一時的な許可を取り消しました","임시 권한을 취소했습니다";
    PermissionOriginRevoked:"已撤销网站授权","Website grant revoked","ウェブサイトへの許可を取り消しました","웹사이트 권한을 취소했습니다";
    PermissionRevokeAll:"撤销全部临时授权","Revoke all grants","すべての許可を取り消す","모두 취소";
    PermissionConfirm:"确认开启完全访问","Enable Full Access","フルアクセスを有効にする","전체 접근 활성화";
    PermissionRisk:"请核对工作区。命令将绕过沙箱和逐条审批，后果无法撤回。确认在 60 秒后失效。","Check the workspace. Commands bypass the sandbox and individual approval. Effects cannot be undone. Confirm within 60 seconds.","場所を確認してください。サンドボックスと個別の承認を省略し、結果は元に戻せません。60秒以内に確認してください。","작업 공간을 확인하세요. 샌드박스와 개별 승인 없이 실행되며 되돌릴 수 없습니다. 60초 이내에 확인하세요.";
    PermissionCancel:"取消","Cancel","キャンセル","취소";
    PermissionUnavailable:"命令沙箱不可用，仍可使用文件工具。","Command sandbox unavailable. File tools still work.","コマンド用サンドボックスが使えません。ファイル操作は可能です。","명령 샌드박스를 사용할 수 없습니다. 파일 도구는 계속 사용할 수 있습니다.";
    PermissionProbeReady:"MXC 隔离检查已通过，工作区命令无法联网。","MXC isolation check passed. Workspace commands run offline.","MXC の分離確認に成功しました。ワークスペースのコマンドはオフラインで実行されます。","MXC 격리 확인을 통과했습니다. 작업 공간 명령은 오프라인에서 실행됩니다.";
    PermissionHostOff:"当前策略不允许申请本机执行。","Current policy blocks host command requests.","現在のポリシーではホスト実行を申請できません。","현재 정책에서는 호스트 실행을 요청할 수 없습니다.";
    PermissionHostBusy:"请先关闭 Ask 和 Plan 并等待任务结束。","Finish active tasks and turn off Ask and Plan first.","タスクの完了を待ち、Ask と Plan をオフにしてください。","작업이 끝난 후 Ask와 Plan을 끄세요.";
    PermissionHostArmed:"请重新提出请求。每条本机命令仍需审阅并单次批准。","Ask again to request a command. Each host command still needs review and one-time approval.","もう一度依頼してください。ホスト上のコマンドごとに確認と1回限りの承認が必要です。","다시 요청하세요. 각 호스트 명령에는 검토와 일회성 승인이 필요합니다.";
    PermissionReviewHost:"查看本机命令","Review host command","ホストコマンドを確認","호스트 명령 검토";
    PermissionRunHost:"在本机执行一次","Run on host once","ホストで1回実行","호스트에서 한 번 실행";
    PermissionReviewWarning:"请求在本机执行命令。查看完整命令后再决定，查看不会执行命令。","Host execution requested. Review the full command before deciding. Review does not run it.","ホストでの実行が求められています。コマンド全体を確認してから判断してください。確認だけでは実行されません。","호스트 실행 요청입니다. 전체 명령을 검토한 후 결정하세요. 검토만으로 실행되지는 않습니다.";
    PermissionRunWarning:"此命令及子进程将在沙箱外运行，可访问本机文件、凭据和网络。","This command and its children will run outside the sandbox with access to your files, credentials and network.","このコマンドと子プロセスはサンドボックス外で実行され、ファイル、認証情報、ネットワークにアクセスできます。","이 명령 및 하위 프로세스는 샌드박스 밖에서 실행되며 파일, 자격 증명, 네트워크에 접근할 수 있습니다.";
    PermissionPrivacy:"文件内容和工具输出可能发送给模型。","File contents and tool output may be sent to the model.","ファイル内容やツール出力がモデルに送信される場合があります。","파일 내용과 도구 출력이 모델에 전송될 수 있습니다.";
    PermissionWeb:"读取公开网页需要授权。","Reading public web pages requires approval.","公開ウェブページの読み取りには許可が必要です。","공개 웹페이지를 읽으려면 승인이 필요합니다.";
    PermissionInfo:"查看权限详情","Permission details","権限の詳細","권한 세부 정보";
    PermissionWait:"等待确认请求…","Waiting for confirmation…","確認を待っています…","확인 대기 중…";
    PermissionChanges:"切换策略可能中止当前任务并清除临时授权。","Changes may stop this task and clear temporary grants.","変更すると実行中のタスクが停止し、一時的な許可が解除される場合があります。","변경 시 현재 작업이 중지되고 임시 권한이 해제될 수 있습니다.";
    RequestGroup:"请求与重试","Requests","リクエストと再試行","요청 및 재시도";
    ExecutionGroup:"执行与上下文","Steps & context","実行とコンテキスト","실행 및 컨텍스트";
    IterationsHint:"限制智能体在每轮任务中的执行步数","Limits how many steps the agent can take in one turn.","各ターンで実行できるステップ数を制限します。","한 턴에서 에이전트가 실행할 수 있는 단계 수를 제한합니다.";
    AutoSaved:"更改自动保存","Saved automatically","変更は自動保存されます","변경 사항 자동 저장";
    SaveRequired:"更改后需保存","Save to apply","変更後に保存してください","변경 후 저장하세요";
    PendingChanges:"有未保存的更改","Unsaved changes","未保存の変更があります","저장하지 않은 변경 사항";
    ModifiedSetting:"已修改，恢复默认值","Reset to default","変更済み。既定値に戻す","변경됨. 기본값으로 재설정";
    BrowserAccess:"浏览器权限","Permissions","ブラウザの権限","브라우저 권한";
    BrowserPaused:"重新允许智能体控制浏览器后，将恢复以下权限设置","Turn browser control back on to restore these permissions.","ブラウザ操作を再び許可すると、以下の権限が復元されます。","브라우저 제어를 다시 켜면 아래 권한 설정이 복원됩니다.";
    ShortcutEditing:"输入与编辑","Editing","入力と編集","입력 및 편집";
    ShortcutNavigation:"工作区与会话","Workspaces & sessions","ワークスペースとセッション","작업 공간 및 세션";
    General:"通用设置","General","一般設定","일반 설정";
    DefaultMode:"新会话的默认模式","Default mode","新規セッションのモード","새 세션 모드";
    DefaultModeHint:"Agent 逐步执行任务，PTC 可合并多个操作","PTC can run several steps in one call.","Agent は順番に処理し、PTC は複数の操作をまとめて実行できます。","Agent는 단계별로 작업하고 PTC는 여러 작업을 한 번에 처리할 수 있습니다.";
    AutoMode:"默认","Default","既定","기본";
    PtcDefaultUnavailable:"默认（PTC 不可用）","Default (no PTC)","既定（PTC なし）","기본 (PTC 없음)";
    PtcIsolation:"PTC 隔离","PTC isolation","PTC の隔離","PTC 격리";
    PtcScope:"在这里更改会立即保存，适用于当前用户的所有项目。重新打开项目以刷新工具列表。","Oven saves changes immediately for all projects on this account. Reopen the project to refresh its tools.","ここでの変更はこのユーザーの全プロジェクトに直ちに保存されます。ツールを更新するにはプロジェクトを開き直してください。","여기서 변경하면 이 계정의 모든 프로젝트에 즉시 저장됩니다. 도구를 새로 고치려면 프로젝트를 다시 여세요.";
    PtcActiveProcess:"当前会话使用 Windows 进程兼容模式，没有操作系统级隔离。","This session uses Windows process compatibility without OS isolation.","このセッションは OS による隔離なしで Windows プロセス互換モードを使用します。","이 세션은 OS 격리 없이 Windows 프로세스 호환 모드를 사용합니다.";
    PtcActiveSystem:"当前会话使用操作系统级隔离。","This session uses OS isolation.","このセッションは OS による隔離を使用します。","이 세션은 OS 격리를 사용합니다.";
    PtcInactive:"当前会话未提供 PTC。","PTC is unavailable in this session.","このセッションでは PTC を使用できません。","이 세션에서 PTC를 사용할 수 없습니다.";
    PtcAuto:"自动（默认）","Auto (default)","自動（既定）","자동(기본값)";
    PtcRequired:"必须系统隔离","Require OS isolation","OS の隔離を必須にする","OS 격리 필수";
    PtcProcess:"Windows 默认关闭 PTC。进程兼容模式缺少操作系统级隔离，需要单独同意。","Windows leaves PTC off by default. Process compatibility requires separate consent because it lacks OS isolation.","Windows では PTC は既定でオフです。プロセス互換モードには OS による隔離がないため、別途同意が必要です。","Windows에서는 기본적으로 PTC가 꺼져 있습니다. 프로세스 호환 모드는 OS 격리가 없으므로 별도 동의가 필요합니다.";
    PtcAllowed:"已允许 Windows 进程兼容模式。撤销后 Windows 将停用 PTC。","Windows process compatibility is allowed. Revoking it disables PTC on Windows.","Windows プロセス互換モードを許可済みです。取り消すと Windows で PTC が無効になります。","Windows 프로세스 호환 모드가 허용되었습니다. 철회하면 Windows에서 PTC가 비활성화됩니다.";
    PtcReview:"了解兼容模式…","Review compatibility…","互換モードを確認…","호환 모드 검토…";
    PtcRevoke:"撤销兼容模式","Revoke compatibility","互換モードを取り消す","호환 모드 철회";
    PtcConfirm:"允许 Windows 进程兼容模式？","Allow Windows process compatibility?","Windows プロセス互換モードを許可しますか？","Windows 프로세스 호환 모드를 허용할까요?";
    PtcConsent:"当前用户的所有项目都将允许模型生成的 JavaScript 在独立的 QuickJS 进程中运行，没有操作系统级隔离。QuickJS 漏洞可能使模型以你的用户权限访问文件、凭据和网络。\n\n此授权独立于本机环境、完全访问和 MXC。可随时在「运行与权限」中撤销。更改后请重新打开项目以刷新工具列表。","This allows model-generated JavaScript to run in a separate QuickJS process without OS isolation for all projects on your account. A QuickJS vulnerability could expose your files, credentials and network with your user privileges.\n\nThis permission is independent of Native, Full Access and MXC. Revoke it anytime in Limits & permissions. Reopen the project after changes to refresh its tools.","このユーザーの全プロジェクトで、モデルが生成した JavaScript を OS による隔離のない個別の QuickJS プロセスで実行します。QuickJS の脆弱性により、ユーザー権限でファイル、認証情報、ネットワークにアクセスされる恐れがあります。\n\nこの許可はネイティブ、フルアクセス、MXC とは独立しています。実行と権限でいつでも取り消せます。変更後はプロジェクトを開き直してください。","이 계정의 모든 프로젝트에서 모델이 생성한 JavaScript가 OS 격리 없이 별도의 QuickJS 프로세스에서 실행됩니다. QuickJS 취약점으로 인해 사용자 권한으로 파일, 자격 증명과 네트워크에 접근할 수 있습니다.\n\n이 권한은 네이티브, 전체 액세스 및 MXC와 별개입니다. 실행 및 권한에서 언제든지 철회할 수 있습니다. 변경 후 도구를 새로 고치려면 프로젝트를 다시 여세요.";
    PtcAllow:"允许兼容模式","Allow compatibility","互換モードを許可","호환 모드 허용";
    PtcStorage:"无法安全读取 PTC 设置。请检查用户配置的权限和链接。","Cannot verify PTC settings. Check user configuration permissions and links.","PTC 設定を安全に読み取れません。ユーザー設定の権限とリンクを確認してください。","PTC 설정을 안전하게 읽을 수 없습니다. 사용자 설정의 권한과 링크를 확인하세요.";
    PtcObserver:"只读观察端无法修改 PTC 设置。","Read-only observers cannot change PTC settings.","読み取り専用のクライアントは PTC 設定を変更できません。","읽기 전용 클라이언트는 PTC 설정을 변경할 수 없습니다.";
    PtcSaved:"已保存 PTC 设置。请重新打开项目以刷新工具列表。","PTC settings saved. Reopen the project to refresh its tools.","PTC 設定を保存しました。ツールを更新するにはプロジェクトを開き直してください。","PTC 설정을 저장했습니다. 도구를 새로 고치려면 프로젝트를 다시 여세요.";
    PtcWindows:"此会话未提供 PTC。请在设置 → 运行与权限中检查隔离选择，以及是否禁用了 PTC 或读取工具。","PTC is unavailable here. Check isolation under Settings → Limits & permissions and whether PTC or read tools are disabled.","PTC は使用できません。設定 → 実行と権限の隔離と、PTC や読み取りツールが無効でないかを確認してください。","PTC를 사용할 수 없습니다. 설정 → 실행 및 권한에서 격리 옵션과 PTC 또는 읽기 도구의 비활성화 여부를 확인하세요.";
    PtcProcessHelp:"独立 QuickJS 进程，没有操作系统级隔离。","Separate QuickJS process without OS isolation.","個別の QuickJS プロセスで実行。OS による隔離はありません。","OS 격리 없이 별도의 QuickJS 프로세스에서 실행합니다.";
    PtcSystemHelp:"通过操作系统隔离的 JavaScript 批量处理文件。","Run batch file operations with OS-isolated JavaScript.","OS で隔離された JavaScript でファイルを一括処理します。","OS로 격리된 JavaScript로 파일을 일괄 처리합니다.";
    PtcUnsupported:"此平台尚不支持 PTC。","PTC is not supported on this platform.","このプラットフォームでは PTC がサポートされていません。","이 플랫폼은 아직 PTC를 지원하지 않습니다.";
    PtcSessionUnavailable:"本会话未提供 PTC。请检查配置是否禁用了 PTC，以及工作区是否有可用的读取工具。","PTC is unavailable in this session. Check whether PTC is disabled in configuration or the workspace lacks a read tool.","このセッションでは PTC を使用できません。設定で PTC が無効になっていないか、読み取りツールが使えるかを確認してください。","이 세션에서는 PTC를 사용할 수 없습니다. 설정에서 PTC가 비활성화되었는지, 사용 가능한 읽기 도구가 있는지 확인하세요.";
    Appearance:"外观","Appearance","外観","테마";
    Light:"浅色","Light","ライト","라이트";
    Dark:"深色","Dark","ダーク","다크";
    System:"跟随系统","System","システム","시스템";
    DecreaseFont:"减小字号","Decrease font size","文字を小さくする","글꼴 크기 줄이기";
    IncreaseFont:"增大字号","Increase font size","文字を大きくする","글꼴 크기 늘리기";
    ColorTheme:"配色主题","Theme","配色テーマ","색상 테마";
    Classic:"经典","Classic","クラシック","클래식";
    Bay:"海湾","Bay","入り江","바다";
    Pine:"松林","Pine","松林","소나무";
    Parchment:"羊皮纸","Parchment","羊皮紙","양피지";
    FontFamily:"界面字体","App font","画面のフォント","인터페이스 글꼴";
    FontSize:"消息字号","Font size","メッセージの文字サイズ","메시지 글꼴 크기";
    SessionOnly:"仅调整会话消息的字号","Applies to messages only.","セッションの本文のみに適用されます。","세션 메시지 크기만 변경됩니다.";
    Steps:"任务步骤","Steps","作業ステップ","작업 단계";
    FoldAfter:"回答结束后收起","Collapse when done","回答後に折りたたむ","답변 후 접기";
    KeepOpen:"保持展开","Keep expanded","展開したまま","펼친 상태 유지";
    FoldedReplies:"步骤收起后显示","Show when collapsed","ステップを閉じたときの表示","단계를 접었을 때 표시";
    FinalOnly:"最终回复","Final reply only","最後の回答","최종 답변";
    RestoreWindow:"启动时恢复上次会话","Restore previous session","起動時に前回のセッションを開く","시작할 때 마지막 세션 다시 열기";
    AllReplies:"全部回复","All replies","すべての回答","모든 답변";
    Language:"界面语言","Language","表示言語","표시 언어";
    Mcp:"MCP 服务器","MCP servers","MCP サーバー","MCP 서버";
    Skills:"技能","Skills","スキル","스킬";
    InstalledSkills:"已安装","Installed","インストール済み","설치됨";
    NoInstalledSkills:"还没有技能，可以新建或从技能市场安装","Create a skill or install one from the marketplace.","スキルを作成するか、マーケットからインストールしてください。","스킬을 만들거나 마켓에서 설치하세요.";
    SkillHint:"新技能从下次会话起生效。如有同名技能，优先使用工作区 .oven/skills 目录中的版本","New skills take effect in new sessions. A skill with the same name in the workspace’s .oven/skills folder takes priority.","新しいスキルは次のセッションから使えます。ワークスペースの .oven/skills に同名のスキルがある場合は、そちらが優先されます。","새 스킬은 다음 세션부터 쓸 수 있습니다. 작업 공간의 .oven/skills 폴더에 같은 이름의 스킬이 있으면 작업 공간 스킬이 우선합니다.";
    SkillName:"技能名称","Skill name","スキル名","스킬 이름";
    SkillBody:"技能指令","Skill instructions","スキルの指示","스킬 지침";
    BadSkill:"请填写全部内容。名称只允许字母、数字、连字符和下划线","Complete all fields. Use letters, numbers, hyphens or underscores in names.","全項目を入力してください。名前には文字、数字、ハイフン、下線が使えます。","모든 항목을 입력하세요. 이름에는 문자, 숫자, 하이픈, 밑줄만 허용됩니다.";
    SkillExists:"已有同名技能目录。请换个名字","A skill folder with this name already exists. Choose another name.","同じ名前のスキルフォルダがあります。別の名前を入力してください。","같은 이름의 스킬 폴더가 있습니다. 다른 이름을 입력하세요.";
    AddSkill:"新建技能","Create skill","スキルを作成","스킬 만들기";
    SkillMarket:"技能市场","Skill marketplace","スキルマーケット","스킬 마켓";
    OpenSkillMarket:"打开技能市场","Open marketplace","マーケットを開く","마켓 열기";
    MarketSearch:"搜索 ModelScope 技能","Search ModelScope skills","ModelScope のスキルを検索","ModelScope 스킬 검색";
    MarketEmpty:"未找到匹配的技能，请尝试其他关键词","No matching skills. Try another search.","該当するスキルがありません。別のキーワードをお試しください。","일치하는 스킬이 없습니다. 다른 키워드로 검색하세요.";
    MarketDownloads:"下载量","Downloads","ダウンロード数","다운로드 수";
    MarketLicense:"许可证","License","ライセンス","라이선스";
    MarketInstall:"为当前用户安装","Install for this user","このユーザーにインストール","현재 사용자에게 설치";
    MarketReview:"请先检查指令和附带文件。第三方技能会影响新会话中的智能体行为，只安装你信任的内容。","Review the instructions and bundled files. Third-party skills can influence the agent in new sessions. Only install skills you trust.","指示と同梱ファイルを確認してください。外部スキルは新しいセッションでの動作に影響します。信頼できるものだけをインストールしてください。","지침과 포함된 파일을 검토하세요. 외부 스킬은 새 세션에서 에이전트의 동작에 영향을 줄 수 있습니다. 신뢰하는 스킬만 설치하세요.";
    MarketFiles:"附带文件","Bundled files","同梱ファイル","포함된 파일";
    MarketInstalled:"技能已安装，下次新建会话时生效","Skill installed. It will be available in new sessions.","インストールしました。新しいセッションで使えます。","스킬을 설치했습니다. 새 세션에서 사용할 수 있습니다.";
    MarketExists:"已有同名技能，为避免覆盖，无法安装","A skill with this name already exists. Oven will keep the existing copy.","同名のスキルがあります。既存のスキルは上書きされません。","같은 이름의 스킬이 있습니다. 기존 스킬은 덮어쓰지 않습니다.";
    MarketNetwork:"暂时无法访问技能市场，请检查网络后重试","Could not reach the marketplace. Check your connection and retry.","マーケットに接続できません。ネットワークを確認して再試行してください。","마켓에 연결할 수 없습니다. 네트워크를 확인한 후 다시 시도하세요.";
    MarketResponse:"无法读取市场返回的数据，请稍后重试","Could not read the marketplace response. Try again later.","マーケットの応答を読み取れません。しばらくしてから再試行してください。","마켓 응답을 읽을 수 없습니다. 나중에 다시 시도하세요.";
    MarketLimit:"技能包过大或文件过多，无法预览和安装","This package is too large or contains too many files to preview and install.","サイズまたはファイル数が上限を超えたため、プレビューやインストールができません。","패키지가 너무 크거나 파일이 너무 많아 미리 보거나 설치할 수 없습니다.";
    MarketBadPackage:"技能包不安全或缺少有效的 SKILL.md，无法安装","Cannot install this package. It contains unsafe entries or lacks a valid SKILL.md.","安全でない項目があるか、有効な SKILL.md がないため、インストールできません。","안전하지 않은 항목이 있거나 유효한 SKILL.md가 없어 설치할 수 없습니다.";
    MarketWriteFailed:"无法写入用户技能目录，请检查目录权限和可用空间","Could not write to the user skills folder. Check permissions and available space.","ユーザーのスキルフォルダーに書き込めません。権限と空き容量を確認してください。","사용자 스킬 폴더에 쓸 수 없습니다. 권한과 여유 공간을 확인하세요.";
    MarketQueryLong:"搜索词不能超过 256 个字符","Use at most 256 characters for a search.","検索語は 256 文字以内にしてください。","검색어를 256자 이내로 입력하세요.";
    McpHint:"这里只能编辑用户配置中的 [mcps]。清空后保存会移除本节的全部服务器","Edit the [mcps] section of your settings here. Clearing it and saving removes all servers in this section.","ここではユーザー設定の [mcps] だけを編集できます。空のまま保存すると、ここに登録したサーバーがすべて削除されます。","여기서는 사용자 설정의 [mcps]만 편집할 수 있습니다. 내용을 모두 지우고 저장하면 여기에 등록한 서버가 모두 삭제됩니다.";
    BadMcp:"请检查 TOML 格式。每个 [mcps.名称] 都要指定 command 或 url。地址须以 http:// 或 https:// 开头","Check the TOML syntax. Each [mcps.name] needs a command or a url starting with http:// or https://.","TOML の書式を確認してください。各 [mcps.名前] に command または url を指定します。url は http:// か https:// で始めてください。","TOML 문법을 확인하세요. 각 [mcps.이름]에 command 또는 url을 지정하세요. url은 http:// 또는 https://로 시작해야 합니다.";
    EditMcp:"高级配置 · TOML","Edit TOML","詳細設定 · TOML","고급 설정 · TOML";
    McpAdd:"添加服务器","Add server","サーバーを追加","서버 추가";
    McpIntro:"连接本地工具或远程服务。更改将在新会话中生效","Connect local tools or remote services. Changes apply to new sessions.","ローカルツールやリモートサービスに接続します。新しいセッションから適用されます。","로컬 도구나 원격 서비스를 연결합니다. 새 세션부터 적용됩니다.";
    McpEmpty:"尚未添加 MCP 服务器","No MCP servers yet","MCP サーバーはまだありません","아직 MCP 서버가 없습니다";
    McpLocal:"本地命令","Local command","ローカルコマンド","로컬 명령";
    McpRemote:"远程地址","Remote URL","リモート URL","원격 URL";
    McpName:"服务器名称","Server name","サーバー名","서버 이름";
    McpNameExample:"例如 docs","e.g. docs","例　docs","예시 docs";
    McpCommand:"启动命令","Command","起動コマンド","실행 명령";
    McpCommandExample:"例如 npx 或可执行文件路径","e.g. npx or an executable path","例　npx または実行ファイルのパス","예시 npx 또는 실행 파일 경로";
    McpArgs:"启动参数 (可选，每行一个)","Arguments (one per line, optional)","引数（任意、1 行に 1 つ）","인수 (선택 사항, 한 줄에 하나씩)";
    McpToml:"[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"";
    McpArgsExample:"例如 -y","e.g. -y","例　-y","예시 -y";
    McpUrl:"https://example.org/mcp","https://example.org/mcp","https://example.org/mcp","https://example.org/mcp";
    McpWorkspace:"工作区配置","Workspace settings","ワークスペース設定","작업 공간 설정";
    McpDuplicate:"已有同名服务器。请换个名字","A server already uses this name.","同じ名前のサーバーがあります。","같은 이름의 서버가 있습니다.";
    McpBadName:"请填写服务器名称","Enter a server name.","サーバー名を入力してください。","서버 이름을 입력하세요.";
    McpBadCommand:"启动命令只能写一行，请在“启动参数”中填写参数","Enter the command on one line. Add arguments separately.","起動コマンドは 1 行で入力してください。引数は「引数」欄に入力します。","실행 명령은 한 줄로 입력하세요. 인수는 인수란에 따로 입력하세요.";
    McpBadUrl:"请输入完整的 HTTP 或 HTTPS 地址","Enter a full HTTP or HTTPS URL.","完全な HTTP または HTTPS URL を入力してください。","전체 HTTP 또는 HTTPS URL을 입력하세요.";
    McpRemove:"移除服务器","Remove server","サーバーを削除","서버 삭제";
    McpConfirm:"确认移除","Confirm removal","削除を確定","삭제 확인";
    McpAdvancedHint:"可在高级配置中编辑环境变量和请求头","Use the TOML editor to set environment variables and headers.","環境変数とヘッダーは詳細設定で編集できます。","환경 변수 및 헤더는 고급 설정에서 편집하세요.";
    UserConfig:"用户配置","User configuration","ユーザー設定","사용자 설정";
    EditConfig:"打开配置文件","Open config file","設定ファイルを開く","설정 파일 열기";
    Reveal:"显示位置","Show in folder","フォルダで表示","폴더에서 보기";
    Reload:"重新加载","Reload","再読み込み","새로고침";
    Timeout:"请求超时 (秒)","Request timeout (s)","タイムアウト（秒）","요청 제한 시간(초)";
    Retries:"失败重试次数","Max retries","再試行回数","재시도 횟수";
    Iterations:"每轮最大步数","Max steps per turn","1ターンの最大ステップ数","턴당 최대 단계 수";
    CompactThreshold:"上下文自动压缩比例","Auto-compaction threshold","コンテキストの自動圧縮しきい値","컨텍스트 자동 압축 기준";
    TitleModel:"会话标题模型","Session title model","セッションタイトルのモデル","세션 제목 모델";
    TitleModelHint:"默认使用 DeepSeek 随回复返回的标题。指定服务商/模型后，Oven 会将首条消息的前 600 个字符发送给该模型，可能产生额外费用。","By default, Oven uses titles from DeepSeek replies. If you choose a model, it receives up to 600 characters of your first message. Extra charges may apply.","既定では DeepSeek の応答に含まれるタイトルを使います。プロバイダー/モデルを指定すると最初のメッセージの先頭 600 文字までが送信され、追加料金が発生する場合があります。","기본적으로 DeepSeek 응답에 포함된 제목을 사용합니다. 제공업체/모델을 지정하면 첫 메시지의 처음 600자까지 해당 모델로 전송되며 추가 비용이 발생할 수 있습니다.";
    NativeTitle:"仅使用原生标题","Built-in titles only","標準のタイトルのみ","기본 제공 제목만";
    NoTitle:"使用首条消息","First message","最初のメッセージ","첫 메시지";
    BadTitleModel:"请输入 native、off 或 服务商/模型 ID。","Enter native, off or a provider/model ID.","native、off または プロバイダー/モデル ID を入力してください。","native, off 또는 제공업체/모델 ID를 입력하세요.";
    CompactThresholdHint:"上下文用量达到设定比例时自动压缩。设为 0 可关闭","Compact context at this percentage. Set to 0 to disable.","使用率がこの値に達すると自動圧縮します。0 で無効になります。","컨텍스트 사용률이 이 비율에 도달하면 자동으로 압축합니다. 0으로 설정하면 꺼집니다.";
    BadCompactThreshold:"请输入 0 到 100 之间的整数百分比","Enter a whole percentage from 0 to 100.","0 から 100 までの整数で割合を入力してください。","0에서 100 사이의 정수로 백분율을 입력하세요.";
    ConfigSaved:"已保存。新建会话后生效，当前会话不受影响","Saved. Changes apply to new sessions only.","保存しました。変更は新しいセッションに適用されます。開いているセッションの設定は変わりません。","저장했습니다. 변경 사항은 새 세션부터 적용되며 현재 세션에는 영향을 주지 않습니다.";
    BadConfig:"无法读取配置，请打开 config.toml 检查","Cannot read settings. Check config.toml.","設定を読み込めません。config.toml を確認してください。","설정을 읽을 수 없습니다. config.toml을 확인하세요.";
    BadNumbers:"请输入整数。超时和步数至少为 1，重试次数可以为 0","Enter whole numbers. Timeout and step limit must be at least 1. Retries can be 0.","整数を入力してください。タイムアウトとステップ数は 1 以上、再試行回数は 0 以上です。","정수를 입력하세요. 제한 시간과 단계 수는 1 이상이어야 합니다. 재시도 횟수는 0으로 설정할 수 있습니다.";
    ConfigReloadWarning:"配置已在其他位置更改。重新加载会清除未保存的修改，请先记下修改的值","Settings changed elsewhere. Copy your edits before reloading or you’ll lose them.","設定が外部で変更されました。再読み込みすると未保存の変更が失われるため、先に変更内容を控えてください。","다른 곳에서 설정이 변경되었습니다. 다시 불러오면 저장하지 않은 변경 사항이 사라지므로 먼저 기록하세요.";
    McpReloadWarning:"配置已在其他位置更改。请先复制修改的内容，再取消编辑并重新加载","Settings changed elsewhere. Copy your edits, then cancel and reload.","設定が外部で変更されました。編集内容をコピーしてからキャンセルし、再読み込みしてください。","다른 곳에서 설정이 변경되었습니다. 변경 내용을 복사한 후 취소하고 다시 불러오세요.";
    ShortcutReloadWarning:"快捷键配置已更改。请重新加载后再次设置此快捷键","Shortcuts changed elsewhere. Reload and set this shortcut again.","ショートカットが変更されました。再読み込みして設定し直してください。","단축키가 변경되었습니다. 다시 불러온 후 이 단축키를 다시 설정하세요.";
    ConfigChanged:"配置已在其他位置更改，请重新加载后再试","Settings changed elsewhere. Reload before saving.","設定が外部で変更されました。保存前に再読み込みしてください。","다른 곳에서 설정이 변경되었습니다. 저장하기 전에 다시 불러오세요.";
    ConfigFailed:"无法写入用户配置，请检查文件权限","Cannot save settings. Check file permissions.","設定を保存できません。ファイルの権限を確認してください。","설정을 저장할 수 없습니다. 파일 권한을 확인하세요.";
    RecentFailed:"无法保存最近工作区，请检查用户目录的写入权限","Could not save recent workspaces","最近のワークスペースを保存できません","최근 작업 공간을 저장할 수 없습니다";
    Open:"打开工作区","Open workspace","ワークスペースを開く","작업 공간 열기";
    WorkspaceRequired:"打开工作区以开始会话","Open a workspace to start a session","ワークスペースを開いてセッションを開始","작업 공간을 열어 세션을 시작하세요";
    ChooseHint:"Oven 可在工作区读写文件、运行命令。请只打开您信任的文件夹","Only open folders you trust. Oven can read and write files and run commands there.","信頼できるフォルダだけを開いてください。Oven はその中でファイルの読み書きやコマンドの実行ができます。","신뢰하는 폴더만 여세요. Oven은 이 폴더에서 파일을 읽고 쓰거나 명령을 실행할 수 있습니다.";
    Session:"会话","Session","セッション","세션";
    New:"新建会话","New session","新しいセッション","새 세션";
    PinSession:"置顶会话","Pin session","セッションを固定","세션 고정";
    CopyTitle:"复制标题","Copy title","タイトルをコピー","제목 복사";
    UnpinSession:"取消置顶","Unpin session","固定を解除","고정 해제";
    DeleteSession:"删除会话","Delete session","セッションを削除","세션 삭제";
    ConfirmDelete:"此会话及其草稿、附件和执行记录将永久删除。工作区文件会保留。确定删除？","This session, its draft, attachments and traces will be permanently deleted. Workspace files will be kept. Delete session?","このセッション、下書き、添付ファイル、実行記録は元に戻せません。ワークスペースのファイルは保持されます。削除しますか？","세션, 초안, 첨부 파일 및 실행 기록이 영구 삭제됩니다. 작업 공간 파일은 유지됩니다. 삭제할까요?";
    CancelDelete:"取消","Cancel","キャンセル","취소";
    DeletingDuringImport:"正在添加附件，请稍后再删除会话","Wait for attachments to finish importing before deleting sessions.","添付ファイルの追加が完了してから削除してください。","첨부 파일 추가가 끝난 후 세션을 삭제하세요.";
    DeletingDuringMemory:"正在处理工作区记忆，请稍后再删除会话","Wait for workspace notes to finish updating before deleting sessions.","メモの更新が完了してから削除してください。","작업 공간 메모 업데이트가 끝난 후 세션을 삭제하세요.";
    SessionBusy:"当前操作尚未完成，请稍后再删除会话","Wait for the current operation to finish before deleting sessions.","現在の操作が完了してからセッションを削除してください。","현재 작업이 끝난 후 세션을 삭제하세요.";
    ResizeSidebar:"调整工作区侧栏宽度","Resize workspace sidebar","ワークスペースのサイドバーの幅を調整","작업 공간 사이드바 너비 조절";
    ShowSidebar:"展开工作区侧栏","Show workspace sidebar","ワークスペースのサイドバーを表示","작업 공간 사이드바 표시";
    HideSidebar:"收起工作区侧栏","Hide workspace sidebar","ワークスペースのサイドバーを隠す","작업 공간 사이드바 숨기기";
    ShowWorkbench:"展开工作台","Show workbench","ワークベンチを表示","작업대 표시";
    HideWorkbench:"收起工作台","Hide workbench","ワークベンチを隠す","작업대 숨기기";
    WorkspaceActions:"工作区操作","Workspace actions","ワークスペース操作","작업 공간 메뉴";
    EditSend:"编辑并重新发送","Edit and resend","編集して再送信","수정 후 다시 보내기";
    EditingMessage:"编辑中","Editing","編集中","편집 중";
    CancelEdit:"取消编辑","Cancel edit","編集をキャンセル","수정 취소";
    ConfirmEdit:"重新发送","Resend","再送信","다시 보내기";
    EditHint:"重新发送将替换此消息并移除后续消息。已修改的文件不会回退","Resending replaces this message and removes later messages. File changes remain.","再送信するとメッセージが置き換わり、以降のメッセージが削除されます。ファイルの変更は残ります。","다시 보내면 이 메시지가 교체되고 이후 메시지가 삭제됩니다. 파일 변경 사항은 유지됩니다.";
    SessionActions:"会话操作","Session actions","セッション操作","세션 메뉴";
    Queued:"待发送","Queued","送信待ち","전송 대기";
    Unqueue:"撤回到输入框","Return to draft","入力欄に戻す","입력창으로 되돌리기";
    WaitingToSend:"等待发送","Waiting to send","送信待ち","전송 대기 중";
    SendNow:"立即发送","Send now","今すぐ送信","지금 보내기";
    SendingToTurn:"正在加入当前任务","Adding to the current task","現在のタスクに追加中","현재 작업에 추가하는 중";
    MoreMessages:"还有 {count} 条消息","{count} more messages","ほか {count} 件のメッセージ","메시지 {count}개 더 보기";
    OneMoreMessage:"还有 1 条消息","1 more message","ほか 1 件のメッセージ","메시지 1개 더 보기";
    RemoveAttachment:"移除附件","Remove attachment","添付ファイルを削除","첨부 파일 제거";
    NoModels:"暂无可用模型。请添加服务商或输入模型 ID","No models available. Add a provider or enter a model ID.","利用できるモデルがありません。プロバイダーを追加するか、モデル ID を入力してください。","사용할 수 있는 모델이 없습니다. 제공업체를 추가하거나 모델 ID를 입력하세요.";
    NoModelMatch:"未找到匹配的模型。可输入完整的模型 ID 切换模型","No matches. Enter the full model ID to switch.","該当するモデルがありません。モデル ID をすべて入力して切り替えられます。","일치하는 모델이 없습니다. 모델 ID 전체를 입력하면 전환할 수 있습니다.";
    Schedules:"定时任务","Scheduled tasks","スケジュール","예약 작업";
    ScheduleNew:"新建任务","New task","新規タスク","새 작업";
    ScheduleEmpty:"还没有定时任务","No scheduled tasks yet","スケジュールはありません","예약된 작업이 없습니다";
    ScheduleHint:"按本地时间在所选工作区新建会话，关闭窗口后仍会运行。","Each run starts a new chat in this workspace, even when the window is closed. Times are local.","現地時間にこのワークスペースで新規チャットを開始します。ウィンドウを閉じても実行されます。","현지 시간에 이 작업 공간에서 새 대화를 시작합니다. 창을 닫아도 실행됩니다.";
    ScheduleName:"任务名称","Task name","タスク名","작업 이름";
    SchedulePrompt:"任务指令","Instructions","指示","작업 지침";
    ScheduleOnce:"仅一次","Once","1 回のみ","한 번";
    ScheduleDaily:"每天","Daily","毎日","매일";
    ScheduleInterval:"固定间隔","Interval","間隔","반복 간격";
    ScheduleMinutes:"间隔（分钟）","Interval in minutes","間隔（分）","간격(분)";
    ScheduleWhen:"本地时间","Local time","現地時間","현지 시간";
    ScheduleMissingName:"请填写任务名称","Enter a task name.","タスク名を入力してください","작업 이름을 입력하세요";
    ScheduleMissingPrompt:"请填写任务指令","Enter task instructions.","タスクの指示を入力してください","작업 지침을 입력하세요";
    ScheduleInvalidDaily:"请输入有效的本地时间，例如 09:30","Enter a valid local time, such as 09:30.","有効な現地時間を入力してください（例 09:30）","올바른 현지 시간을 입력하세요(예 09:30)";
    ScheduleInvalidMinutes:"间隔分钟数必须是正整数","Enter a positive whole number of minutes.","間隔は正の整数で入力してください（分）","간격은 양의 정수로 입력하세요(분)";
    ScheduleInvalidOnce:"请输入未来的本地时间，格式为 YYYY-MM-DD HH:MM","Enter a future local time in YYYY-MM-DD HH:MM format.","未来の現地時間を YYYY-MM-DD HH:MM 形式で入力してください","미래의 현지 시간을 YYYY-MM-DD HH:MM 형식으로 입력하세요";
    ScheduleSave:"保存并启用","Save and enable","保存して有効化","저장 및 활성화";
    ScheduleDelete:"删除任务","Delete task","タスクを削除","작업 삭제";
    ScheduleEnable:"启用任务","Enable task","有効にする","작업 활성화";
    SchedulePause:"暂停任务","Pause task","一時停止","작업 일시 중지";
    SchedulePaused:"已暂停","Paused","一時停止中","일시 중지됨";
    ScheduleNext:"下次执行","Next run","次回","다음 실행";
    ScheduleNow:"立即运行","Run now","今すぐ実行","지금 실행";
    ScheduleSession:"查看会话","Open chat","チャットを開く","대화 열기";
    ScheduleInterrupted:"运行中断","Interrupted","中断","중단됨";
    ScheduleLoadFailed:"无法读取定时任务，请刷新列表重试","Can’t load scheduled tasks. Refresh the list and try again.","スケジュールを読み込めません。一覧を更新してもう一度お試しください。","예약 작업을 불러올 수 없습니다. 목록을 새로 고친 후 다시 시도하세요.";
    ScheduleSaveFailed:"未能保存定时任务，请检查输入并确认任务未在运行","Couldn’t save the scheduled task. Check the fields and make sure the task isn’t running.","スケジュールを保存できません。入力内容とタスクが実行中でないことを確認してください。","예약 작업을 저장하지 못했습니다. 입력 내용과 작업이 실행 중인지 확인하세요.";
    ScheduleRequestFailed:"无法确认操作结果，请刷新列表查看任务状态","Couldn’t confirm the change. Refresh the list to check the task status.","操作結果を確認できません。一覧を更新してタスクの状態を確認してください。","작업 결과를 확인할 수 없습니다. 목록을 새로 고쳐 작업 상태를 확인하세요.";
    ScheduleRunFailed:"定时任务执行失败","Scheduled task failed","スケジュールの実行に失敗しました","예약 작업 실행에 실패했습니다";
    Workspaces:"工作区","Workspaces","ワークスペース","작업 공간";

    QuickActions:"快捷操作","Quick actions","クイック操作","빠른 작업";
    Search:"搜索工作区或会话","Search workspaces and sessions","ワークスペースやセッションを検索","작업 공간 및 세션 검색";
    SearchAll:"搜索工作区、会话或操作","Search workspaces, sessions or actions","ワークスペース、セッション、操作を検索","작업 공간, 세션 또는 작업 검색";
    SearchTitles:"搜索会话标题","Search session titles","セッションのタイトルを検索","세션 제목 검색";
    SearchActions:"搜索快捷操作","Search quick actions","クイック操作を検索","빠른 작업 검색";
    SearchAttention:"搜索待处理的工作区或会话","Search workspaces or sessions needing attention","対応が必要なワークスペースやセッションを検索","확인이 필요한 작업 공간 또는 세션 검색";
    SearchKeys:"Tab 切换范围　↑↓ 选择　↵ 打开","Tab change scope   ↑↓ select   ↵ open","Tab 範囲切替　↑↓ 選択　↵ 開く","Tab 범위 전환　↑↓ 선택　↵ 열기";
    ClearSearch:"清除搜索","Clear search","検索をクリア","검색 지우기";
    SearchEmpty:"还没有会话","No sessions yet","まだセッションがありません","아직 세션이 없습니다";
    SearchNoResultsHint:"试试更短的关键词，或切换搜索范围","Try fewer words or change the search scope.","キーワードを減らすか、検索範囲を変えてください。","검색어를 줄이거나 검색 범위를 바꿔 보세요.";
    NoMatch:"未找到匹配项","No matches found","該当する項目がありません","검색 결과 없음";
    LoadingSession:"正在加载会话...","Loading session…","セッションを読み込み中…","세션 불러오는 중…";
    Opening:"正在打开工作区...","Opening workspace…","ワークスペースを開いています…","작업 공간 여는 중…";
    ReadOnlySession:"会话只读","Read-only","読み取り専用","읽기 전용";
    ReadOnlyDraftHint:"可先写草稿。当前控制会话的窗口或终端退出后，最早连接的只读端会自动接手","Draft here. When the controller leaves, the first viewer takes control.","下書きできます。操作中の端末が離れると、最初に参加した端末に操作権が移ります。","초안을 작성할 수 있습니다. 제어 중인 창이 나가면 먼저 참여한 창이 제어권을 받습니다.";
    Closed:"会话已关闭","Session closed","セッション終了","세션 종료됨";
    Expired:"请求已失效","This request has expired.","このリクエストは期限切れです。","요청이 만료되었습니다.";
    SaveGeneralFailed:"无法保存界面设置，请检查用户目录的写入权限","Could not save interface settings","画面設定を保存できません","화면 설정을 저장할 수 없습니다";
    SaveLayoutFailed:"无法保存窗口布局，请检查用户目录的写入权限","Could not save the window layout","ウィンドウの配置を保存できません","창 레이아웃을 저장할 수 없습니다";
    SavePinsFailed:"无法保存会话置顶状态，请检查用户目录的写入权限","Could not save pinned sessions","セッションの固定状態を保存できません","세션 고정 상태를 저장할 수 없습니다";
    SaveLanguageFailed:"无法保存语言设置，请检查用户目录的写入权限","Could not save your language preference","言語設定を保存できません","언어 설정을 저장할 수 없습니다";
    Providers:"选择服务商","Choose a provider","プロバイダーを選択","제공업체 선택";
    CustomProvider:"自定义服务商","Custom provider","カスタムプロバイダー","사용자 지정 제공업체";
    CustomHint:"使用兼容 OpenAI 的服务地址","Use an OpenAI-compatible endpoint","OpenAI 互換の接続先を使用","OpenAI 호환 주소 사용";
    ProxyHint:"需要兼容 OpenAI 的代理地址","Requires an OpenAI-compatible proxy","OpenAI 互換プロキシが必要です","OpenAI 호환 프록시 필요";
    Configured:"已配置","Configured","設定済み","설정됨";
    Protocol:"接口协议","API protocol","API プロトコル","API 프로토콜";
    ModelId:"模型 ID","Model ID","モデル ID","모델 ID";
    Optional:"可选","Optional","任意","선택 사항";
    EditModel:"编辑模型","Edit model","モデルを編集","모델 편집";
    ProviderReasoning:"默认思考能力","Default reasoning","既定の推論機能","기본 추론 기능";
    ModelReasoning:"模型思考能力","Reasoning","モデルの推論機能","모델 추론 기능";
    ReasoningBuiltIn:"使用内置配置","Use built-in defaults","組み込み設定を使用","기본 제공 설정 사용";
    ReasoningAuto:"自动","Automatic","自動","자동";
    ReasoningInherit:"跟随服务商","Use provider default","プロバイダーに従う","제공업체 기본값";
    ReasoningUnsupported:"不支持","Unsupported","非対応","미지원";
    ReasoningFixed:"始终开启","Always on","常にオン","항상 켜기";
    ReasoningToggle:"仅开关","On/off","オンとオフ","켜기/끄기";
    ReasoningLevels:"按档位","Levels","強度別","단계별";
    ReasoningBudget:"Token 预算","Token budget","トークン予算","토큰 예산";
    ReasoningLevelsHint:"选择模型支持的档位，可多选。至少保留一个强度档位。","Choose the supported options, including at least one reasoning level.","対応する項目を複数選択できます。強度を1つ以上選択してください。","지원하는 옵션을 모두 선택하세요. 강도를 하나 이상 선택해야 합니다.";
    ReasoningBudgetHint:"仅适用于支持 thinking.budget_tokens 的 Chat Completions 接口。","Requires a Chat Completions endpoint that accepts thinking.budget_tokens.","thinking.budget_tokens 対応の Chat Completions API が必要です。","thinking.budget_tokens를 지원하는 Chat Completions API가 필요합니다.";
    MinBudget:"最少 Token","Minimum tokens","最小トークン数","최소 토큰";
    MaxBudget:"最多 Token","Maximum tokens","最大トークン数","최대 토큰";
    InvalidBudget:"预算必须为正整数，最小值不能超过最大值","Enter positive token counts. The minimum can’t exceed the maximum.","正の整数を入力してください。最小値は最大値以下にしてください。","양의 정수를 입력하세요. 최솟값은 최댓값 이하여야 합니다.";
    BudgetOutputLimit:"最小思考预算必须小于最大输出 Token 数","Minimum reasoning budget must be below the output limit.","最小推論予算は最大出力トークン数未満にしてください。","최소 추론 예산은 최대 출력 토큰 수보다 작아야 합니다.";
    WindowLimit:"上下文窗口 (Token)","Context window (tokens)","コンテキスト長（トークン）","컨텍스트 크기(토큰)";
    OutputLimit:"最大输出 (Token)","Max output (tokens)","最大出力（トークン）","최대 출력(토큰)";
    ReservedProvider:"这个名称已被内置服务商占用。请从列表中选择它，或换个名称","This name belongs to a built-in provider. Select it from the list or use another name.","組み込みプロバイダーの名前です。一覧から選ぶか、別の名前を入力してください。","기본 제공업체의 이름입니다. 목록에서 선택하거나 다른 이름을 입력하세요.";
    InvalidModel:"请输入此服务商的模型 ID，不要包含空格","Enter a model ID for this provider without spaces.","スペースを含まないモデル ID を入力してください。","공백 없이 모델 ID를 입력하세요.";
    InvalidLimits:"Token 限制必须为正整数，最大输出不能超过上下文窗口","Token limits must be positive integers. Output cannot exceed the context window.","トークン上限は正の整数で、最大出力はコンテキスト長以下にしてください。","토큰 한도는 양의 정수여야 하며 최대 출력은 컨텍스트 크기를 초과할 수 없습니다.";
    SaveModel:"保存并使用","Save and use","保存して使用","저장 후 사용";
    ModelSwitchHint:"在聊天输入框中点击模型名称，即可切换模型。","Click the model name in the composer to switch models.","チャット入力欄のモデル名をクリックすると、モデルを切り替えられます。","채팅 입력창에서 모델 이름을 클릭해 모델을 전환하세요.";
    NoProviders:"添加服务商以连接云端模型或本地模型。","Add a provider to connect to a cloud or local model.","プロバイダーを追加して、クラウドまたはローカルのモデルに接続します。","제공업체를 추가하여 클라우드 또는 로컬 모델에 연결하세요.";
    NoProviderModels:"暂无模型。可以手动添加模型 ID，或检查服务商设置。","No models listed. Add a model ID manually or check provider settings.","モデルがありません。モデル ID を手動で追加するか、プロバイダー設定を確認してください。","표시할 모델이 없습니다. 모델 ID를 직접 추가하거나 제공업체 설정을 확인하세요.";
    AddProvider:"添加服务商","Add provider","プロバイダーを追加","제공업체 추가";
    ManageProviders:"管理服务商","Manage providers","プロバイダーを管理","제공업체 관리";
    ProviderSettings:"服务商设置","Provider settings","プロバイダー設定","제공업체 설정";
    ProviderKeyHint:"套餐和按量付费连接分别保存密钥和地址。本地服务通常无需密钥。","Plans and metered APIs keep separate keys and URLs. Local servers usually need no key.","プランと従量課金 API のキーと URL は別々に保存されます。通常、ローカルサーバーにキーは不要です。","요금제와 종량제 API의 키와 URL은 별도로 저장됩니다. 로컬 서버는 대개 키가 필요 없습니다.";
    CodingPlan:"编码套餐","Coding plan","コーディングプラン","코딩 요금제";
    MeteredApi:"按量付费 API","Pay-as-you-go API","従量課金 API","종량제 API";
    PlanKeyHint:"请使用套餐对应的密钥和地址。普通 API 地址可能会产生额外费用。","Use the key and URL issued for your plan. A regular API URL may incur extra charges.","プラン専用のキーと URL を使用してください。通常の API の URL では別途料金が発生する場合があります。","요금제 전용 키와 URL을 사용하세요. 일반 API 주소를 사용하면 추가 요금이 발생할 수 있습니다.";
    MeteredKeyHint:"请使用按量付费的 API 密钥。请求可能消耗账户余额。","Use a metered API key. Requests may draw from your account balance.","従量課金 API のキーを使用してください。リクエストはアカウント残高から引き落とされる場合があります。","종량제 API 키를 사용하세요. 요청 비용은 계정 잔액에서 차감될 수 있습니다.";
    ReuseConnection:"沿用此服务商的连接设置。","Use the existing connection for this provider.","このプロバイダーの接続設定を使用します。","이 제공업체의 기존 연결 설정을 사용합니다.";
    SavedDefaults:"更改将应用于此服务商的所有模型。留空的字段保留原值。","Changes apply to all models from this provider. Leave fields blank to keep their values.","変更はこのプロバイダーの全モデルに適用されます。空欄の項目は現在の値を維持します。","변경 사항은 이 제공업체의 모든 모델에 적용됩니다. 비워 두면 기존 값이 유지됩니다.";
    ReplaceKey:"更换 API 密钥（可选）","Replace API key (optional)","API キーを変更（任意）","API 키 변경(선택 사항)";
    BaseUrl:"服务地址","Base URL","ベース URL","기본 URL";
    SetupHint:"桌面版和命令行共用此配置","The desktop app and CLI share these settings.","この設定はデスクトップアプリと CLI で共通です。","데스크톱 앱과 CLI에서 이 설정을 함께 사용합니다.";
    Provider:"例如 my-proxy","e.g. my-proxy","例：my-proxy","예: my-proxy";
    ApiCredential:"API 密钥","API key","API キー","API 키";
    OptionalKey:"API 密钥（可选）","API key (optional)","API キー（任意）","API 키(선택 사항)";
    FindLocalModels:"获取模型列表","Load models","モデル一覧を取得","모델 목록 가져오기";
    FindingLocalModels:"正在获取模型…","Loading models…","モデルを取得中…","모델 불러오는 중…";
    LocalModelsFailed:"无法获取模型。请检查服务地址和认证设置，或手动输入模型 ID。","Couldn’t load models. Check the server address and credentials or enter a model ID.","モデルを取得できません。接続先と認証設定を確認するか、モデル ID を入力してください。","모델을 불러올 수 없습니다. 서버 주소와 인증 설정을 확인하거나 모델 ID를 입력하세요.";
    LocalServerHint:"先启动本地服务，再输入模型 ID。仅在服务开启认证时填写密钥。","Start the local server and enter a model ID. Only authenticated servers need a key.","ローカルサーバーを起動し、モデル ID を入力します。認証が必要な場合のみキーを入力してください。","로컬 서버를 시작하고 모델 ID를 입력하세요. 인증이 필요한 서버에만 키를 입력하세요.";
    Endpoint:"https://…/v1","https://…/v1","https://…/v1","https://…/v1";
    InvalidProvider:"请输入服务商名称，不能包含空格、/、: 或 =","Enter a provider name without spaces, /, : or =.","スペース、/、:、= を含まないプロバイダー名を入力してください。","공백, /, :, = 없이 제공업체 이름을 입력하세요.";
    InvalidCredential:"请输入不含空格的 API 密钥","Enter an API key without spaces.","スペースを含まない API キーを入力してください。","공백 없이 API 키를 입력하세요.";
    AddUrl:"添加备用地址","Add alternate URL","予備の URL を追加","대체 URL 추가";
    ActivateUrl:"设为当前地址","Use this URL","この URL を使用","이 URL 사용";
    RemoveUrl:"移除地址","Remove URL","URL を削除","URL 삭제";
    DuplicateUrl:"该地址已经添加","This URL is already listed.","追加済みの URL です。","이미 추가된 URL입니다.";
    AlternateUrl:"备用地址 (仅手动切换)","Alternate URL (manual switch only)","予備の URL（手動切替のみ）","대체 URL (수동 전환만 가능)";
    InvalidUrl:"请填写有效的 HTTP 或 HTTPS 服务地址，不能包含查询参数或片段","Enter a valid HTTP or HTTPS base URL without a query or fragment.","クエリやフラグメントを含まない有効な HTTP または HTTPS URL を入力してください。","쿼리나 프래그먼트가 없는 유효한 HTTP 또는 HTTPS 주소를 입력하세요.";
    Connecting:"正在连接模型服务...","Connecting to provider…","プロバイダーに接続中…","제공업체에 연결 중…";
    WaitForTurn:"本轮结束后可保存","Wait for the current turn to finish before saving.","ターン終了後に保存できます","턴 종료 후 저장 가능";
    Save:"保存配置","Save","設定を保存","설정 저장";
    Models:"选择模型","Select a model","モデルを選択","모델 선택";
    Switch:"使用输入的 ID","Use typed ID","入力した ID を使用","입력한 ID 사용";
    Configure:"添加模型","Add model","モデルを追加","모델 추가";
    GoBack:"返回","Back","戻る","뒤로";
    BackToApp:"返回应用","Back to app","アプリに戻る","앱으로 돌아가기";
    Back:"返回会话","Back to session","セッションに戻る","세션으로 돌아가기";
    Dismiss:"关闭","Dismiss","閉じる","닫기";
    Restore:"恢复输入","Restore draft","下書きを復元","초안 복원";
    TraceEvent:"事件","Event","イベント","이벤트";
    TraceStart:"起点","Start","開始","시작";
    TraceDuration:"耗时","Duration","所要時間","소요 시간";
    TraceTitle:"时间线","Timeline","タイムライン","타임라인";
    TraceEmpty:"暂无执行记录","No activity yet","実行履歴はまだありません","아직 실행 기록이 없습니다";
    TraceEmptyHint:"开始任务后，可以在这里查看执行过程。","Start a task to see its progress here.","タスクを開始すると、ここに進捗が表示されます。","작업을 시작하면 여기에 진행 상황이 표시됩니다.";
    TraceOverview:"概览","Overview","概要","개요";
    TraceRaw:"原始数据","Raw","生データ","원본";
    TraceLive:"当前轮次","Live turn","現在のターン","현재 턴";
    TraceResize:"调整详情高度","Resize details","詳細の高さを調整","세부 정보 높이 조절";
    TraceClose:"关闭详情","Close details","詳細を閉じる","세부 정보 닫기";
    TraceRead:"读取","Read","読取","읽기";
    TraceEdit:"编辑","Edit","編集","편집";
    TraceWrite:"写入","Write","書込","쓰기";
    TraceSearch:"搜索","Search","検索","검색";
    TraceRun:"执行","Run","実行","실행";
    ByModel:"按模型","By model","モデル別","모델별";
    ByTurn:"按轮次","By turn","ターン別","턴별";
    TraceLoading:"正在读取执行记录...","Loading traces…","実行記録を読み込み中…","실행 기록 불러오는 중…";
    TracePartial:"部分记录不完整","Some records are incomplete","一部の記録が不完全です","일부 기록이 불완전합니다";
    ContextSystem:"系统提示词","System prompt","システムプロンプト","시스템 프롬프트";
    ContextTools:"工具定义","Tool definitions","ツール定義","도구 정의";
    ContextMessages:"消息","Messages","メッセージ","메시지";
    ContextShares:"已用上下文构成 (估算)","Share of used context (estimated)","使用済みコンテキストの内訳（推定）","사용한 컨텍스트 구성 (추정치)";
    ContextSpeed:"生成速度","Generation speed","生成速度","생성 속도";
    UsageScope:"所有工作区 · 本地记录","All workspaces · Local history","全ワークスペース · ローカル履歴","모든 작업 공간 · 로컬 기록";
    UsageWeek:"近 7 天","7 days","過去7日","최근 7일";
    UsageMonth:"近 30 天","30 days","過去30日","최근 30일";
    UsageYear:"近 365 天","365 days","過去365日","최근 365일";
    UsageEmpty:"这段时间没有用量记录","No usage recorded for this period","この期間の使用記録はありません","이 기간에 사용 기록이 없습니다";
    UsageCached:"缓存命中","Cached","キャッシュ","캐시 적중";
    UsageTrend:"Token 用量趋势","Token usage trend","トークン使用量の推移","토큰 사용량 추이";
    UsagePeak:"峰值","Peak","ピーク","최대";
    UsageHitRate:"缓存命中率","Context cache hit rate","コンテキストヒット率","컨텍스트 적중률";
    UsageRate:"命中率","Hit rate","ヒット率","적중률";
    UsageRateHint:"命中缓存的输入 Token 数 ÷ 输入 Token 总数","Cached tokens ÷ input tokens","キャッシュ済みトークン ÷ 入力トークン","캐시 적중 토큰 ÷ 입력 토큰";
    UsageCacheHint:"已计入输入总量的缓存 Token 数","Cached context tokens included in input","入力に含まれるキャッシュ済みトークン","입력에 포함된 캐시된 컨텍스트 토큰";
    UsageCachePartial:"部分请求未报告缓存用量","Some requests omitted cache usage","一部のリクエストでキャッシュ使用量が不明です","일부 요청의 캐시 사용량이 누락되었습니다";
    UsageTokens:"Token 总量","Total tokens","合計トークン","전체 토큰";
    TraceUsage:"用量统计","Usage","使用量","사용량";
    TraceIssues:"失败或已拒绝","Failed or rejected","失敗または拒否","실패 또는 거부";
    TraceClean:"没有失败或被拒绝的事件","No failed or rejected events","失敗・拒否されたイベントはありません","실패하거나 거부된 이벤트 없음";
    TraceSlow:"耗时排行","Slowest","時間順","소요 시간순";
    TraceOther:"其他","Other","その他","기타";
    TraceTotal:"合计","Total","合計","합계";
    TraceTools:"工具调用","Tools","ツール","도구";
    TraceInput:"输入","Input","入力","입력";
    TraceOutput:"输出","Output","出力","출력";
    TraceCost:"预估费用","Est. cost","推定費用","예상 비용";
    TraceMissing:"详情不可用","Details unavailable","詳細なし","세부 정보 없음";
    TraceChild:"子智能体轮次","Subagent turn","サブエージェントのターン","하위 에이전트 턴";
    UnknownCost:"费用未知","Cost unknown","費用不明","비용 알 수 없음";
    TraceTurn:"会话轮次","Turn","ターン","턴";
    TraceModel:"模型请求","Model","モデル要求","모델 요청";
    TraceRejected:"已拒绝","Rejected","拒否済み","거부됨";
    AwaitingApproval:"等待审批","Awaiting approval","承認待ち","승인 대기 중";
    TracePending:"还没有步骤执行完毕","No steps completed yet","完了したステップはありません","아직 완료된 단계가 없습니다";
    GitDiff:"Git 差异","Git diff","Git 差分","Git 차이";
    DiffInline:"行内对比","Inline","インライン","인라인";
    DiffBefore:"修改前","Before","変更前","변경 전";
    DiffAfter:"修改后","After","変更後","변경 후";
    DiffSplit:"左右对比","Side by side","左右に並べて比較","나란히 보기";
    GitScope:"这里显示工作区中所有已跟踪文件相对 HEAD 的改动，也包括这次会话之外的修改。","Shows tracked files that differ from HEAD, including changes made outside this session.","ワークスペース内で Git が追跡しているファイルと HEAD との差分です。このセッション以外での変更も含みます。","작업 공간에서 Git이 추적하는 파일을 HEAD와 비교합니다. 이 세션 밖에서 수정한 내용도 포함됩니다.";
    GitLoading:"正在读取 Git 差异...","Reading Git diff…","Git 差分を読み込み中…","Git 차이 불러오는 중…";
    TurnWorkspace:"本轮工作区改动","Workspace changes this turn","このターンの変更","이번 턴의 작업 공간 변경";
    ToolEdits:"工具编辑记录","Tool edits","ツールの編集履歴","도구 편집 기록";
    FileAdded:"新增","Added","追加","추가";
    FileModified:"修改","Modified","変更","수정";
    FileDeleted:"删除","Deleted","削除","삭제";
    NoPreview:"无历史预览","No saved preview","保存されたプレビューなし","저장된 미리 보기 없음";
    ChangesLoading:"正在读取改动...","Loading changes…","変更を読み込み中…","변경 사항 불러오는 중…";
    MissingDetails:"历史文件清单不可用","Saved file list unavailable","保存されたファイル一覧がありません","저장된 파일 목록을 사용할 수 없습니다";
    PartialLines:"仅统计可比较的文本行","Line totals cover comparable text only","比較可能なテキスト行のみ集計","비교 가능한 텍스트 줄만 집계";
    ChangesLimit:"统计不完整，已达到采集上限","Incomplete · capture limit reached","一部のみ集計 · 上限に達しました","일부만 집계 · 수집 한도 도달";
    ChangesRead:"统计不完整，部分文件无法读取","Incomplete · some files could not be read","一部のファイルを読み取れません","일부 파일을 읽을 수 없습니다";
    ChangesUnsupported:"统计不完整，部分路径无法比较","Incomplete · some paths could not be compared","一部のパスを比較できません","일부 경로를 비교할 수 없습니다";
    ChangesFailed:"工作区扫描未完成","Workspace scan incomplete","ワークスペースのスキャンが未完了です","작업 공간 스캔 미완료";
    ViewChanges:"查看更改","View changes","変更を表示","변경 보기";
    TurnCommits:"Git 提交","Git commits","Git コミット","Git 커밋";
    TurnTests:"测试结果","Test results","テスト結果","테스트 결과";
    TurnFindings:"审查问题","Review findings","レビュー指摘","검토 결과";
    TestPassed:"通过","Passed","成功","통과";
    TestSkipped:"跳过","Skipped","スキップ","건너뜀";
    PreviewUndo:"在编辑器预览撤销，保存后生效","Preview undo in editor, then save to apply","取り消しを確認し、保存して適用","편집기에서 실행 취소를 검토하고 저장하여 적용";
    UndoConflict:"无法唯一匹配本轮改动，或文件有未保存的编辑。请核对差异。","Could not uniquely match the edits, or the file has unsaved changes. Review the diff.","変更箇所を特定できないか、未保存の編集があります。差分を確認してください。","변경 위치가 불명확하거나 저장하지 않은 편집이 있습니다. 차이를 확인하세요.";
    MessageActions:"消息操作","Message actions","メッセージ操作","메시지 작업";
    Changes:"文件变更","Changes","ファイルの変更","파일 변경 사항";
    NoChanges:"暂无文件变更","No changes yet","変更はまだありません","변경 사항 없음";
    Edit:"修改","Edit","編集","수정";
    NoDetail:"无详细内容","No details","詳細なし","세부 정보 없음";
    NoSessionChanges:"本次会话暂无智能体文件操作","No agent edits in this session","このセッションでのエージェントの編集はありません","이 세션에 에이전트의 파일 수정이 없습니다";
    ChangesHint:"查看编辑器和终端对已跟踪文件的修改，请打开「Git 差异」。","Open Git diff to see changes to tracked files from the editor and terminal.","エディターやターミナルでの追跡ファイルの変更は「Git 差分」で確認できます。","편집기와 터미널에서 수정한 추적 파일은 Git 차이에서 확인하세요.";
    Start:"今天想在 {workspace} 中做什么？","What would you like to do in {workspace}?","今日は {workspace} で何をしますか？","오늘 {workspace}에서 무엇을 할까요?";
    StartTask:"今天想做什么？","What would you like to do?","今日は何をしますか？","오늘은 무엇을 할까요?";
    PtcHelp:"批量处理文件，可一次完成查找、修改和验证","Find, edit and verify changes across files in one step.","複数ファイルの検索、編集、検証をまとめて実行します。","여러 파일의 검색, 수정, 검증을 한 번에 처리합니다.";
    AgentHelp:"直接执行任务，可以修改文件、运行命令","Runs tasks directly. Can edit files and run commands.","すぐに作業を始めます。ファイルの編集やコマンドの実行ができます。","바로 작업을 시작합니다. 파일을 수정하고 명령을 실행할 수 있습니다.";
    PlanHelp:"先列步骤，再跟踪进度。可以修改文件、运行命令","Lists the steps and tracks progress. Can edit files and run commands.","手順を整理し、進捗を記録します。ファイルの編集やコマンドの実行もできます。","작업 순서를 정하고 진행 상황을 기록합니다. 파일 수정과 명령 실행도 가능합니다.";
    AskHelp:"可读取文件并回答问题。每次运行命令前都会请您确认","Reads the workspace to answer questions. Asks before running commands.","ワークスペースを調べて質問に答えます。コマンドの実行前に許可を求めます。","작업 공간을 살펴보고 질문에 답합니다. 명령을 실행하기 전에 허락을 구합니다.";
    Draft:"描述任务，用 @ 引用文件","Describe a task or type @ to reference a file…","依頼内容を入力。@ でファイルを指定…","할 일을 입력하세요. @로 파일을 참조할 수 있습니다…";
    SetupKeepsDraft:"草稿已保留。连接模型后，请再次点击发送。","Your draft is still here. After connecting a model, press Send again.","下書きは保持されています。モデルの接続後、もう一度送信してください。","초안이 유지됩니다. 모델 연결 후 보내기를 다시 누르세요.";
    DraftBeforeSetup:"先描述任务，发送时再选择服务商","Describe a task, then choose a provider…","依頼内容を入力し、送信時にプロバイダーを選択","할 일을 입력한 뒤 제공업체를 선택하세요";
    ManagePlugins:"查看和管理插件","View and manage plugins","プラグインを表示・管理","플러그인 보기 및 관리";
    CommandModel:"选择本次对话使用的模型","Choose a model for this conversation","この会話のモデルを選択","이 대화에 사용할 모델 선택";
    CommandMode:"切换会话模式","Switch conversation mode","会話モードを切り替える","대화 모드 전환";
    CommandPermissions:"查看权限、沙箱和命令审批","Review permissions, sandbox and command approvals","権限、隔離、コマンド承認を確認","권한, 샌드박스 및 명령 승인 확인";
    CommandAgents:"在工作台查看和管理子代理","Manage subagents in the workbench","ワークベンチでサブエージェントを管理","작업대에서 하위 에이전트 관리";
    CommandTrace:"打开本次对话的时间线","Open the conversation timeline","この会話のタイムラインを開く","대화 타임라인 열기";
    CommandWatch:"后台监听项目文件或设置定时提醒","Watch a project file or set a timer","プロジェクトファイルの監視またはタイマーの設定","프로젝트 파일 감시 또는 타이머 설정";
    CommandWatchAfter:"设置定时提醒，例如 10m、2h","Set a timer, e.g. 10m or 2h","タイマーを設定（例 10m、2h）","타이머 설정 (예시 10m, 2h)";
    CommandWatchChange:"文件发生变化时提醒","Notify on a file change","ファイル変更時に通知","파일이 변경되면 알림";
    CommandWatchCreate:"文件创建后提醒","Notify when a file appears","ファイル作成時に通知","파일이 생성되면 알림";
    CommandWatchRemove:"文件删除后提醒","Notify when a file disappears","ファイル削除時に通知","파일이 삭제되면 알림";
    CommandWatchList:"查看正在监听和最近触发的事件","List active and recent watches","監視中および最近のイベントを表示","활성 감시와 최근 이벤트 보기";
    CommandWatchStop:"输入监听编号，或 all 停止全部","Enter a watch ID or all","監視番号または all を入力","감시 번호 또는 all 입력";
    Watching:"监听中","Watching","監視中","감시 중";
    WatchStarting:"正在启动监听…","Starting watch…","監視の開始中…","감시 시작 중…";
    WatchAfter:"定时提醒","Timer","タイマー","타이머";
    WatchChange:"文件变化","File change","ファイル変更","파일 변경";
    WatchCreate:"文件创建","File creation","ファイル作成","파일 생성";
    WatchRemove:"文件删除","File removal","ファイル削除","파일 삭제";
    WatchStop:"停止监听","Stop watching","監視を停止","감시 중지";
    WatchChanged:"文件已更改","File changed","ファイルが変更されました","파일이 변경됨";
    WatchCreated:"文件已创建","File created","ファイルが作成されました","파일이 생성됨";
    WatchRemoved:"文件已删除","File removed","ファイルが削除されました","파일이 삭제됨";
    WatchElapsed:"提醒时间到了","Timer elapsed","時間になりました","타이머 종료";
    WatchFinished:"监听有新结果","Watch finished","監視結果が届きました","감시 결과가 도착했습니다";
    WatchTimeout:"监听超时","Watch timed out","監視がタイムアウトしました","감시 시간 초과";
    WatchStopped:"已停止监听","Watch stopped","監視を停止しました","감시가 중지됨";
    WatchesStopped:"已停止 {} 项监听","Watches stopped · {}","監視を {} 件停止しました","감시 {}개 중지됨";
    WatchRemaining:"剩余 {} 秒","{}s left","残り {} 秒","{}초 남음";
    WatchEmpty:"暂无监听。试试 /watch change 文件名 或 /watch after 10m。","No active watches. Try /watch change <file> or /watch after 10m.","監視はありません。/watch change ファイル名 または /watch after 10m をお試しください。","활성 감시가 없습니다. /watch change 파일명 또는 /watch after 10m을 사용하세요.";
    WatchExists:"文件已存在，无法监听创建","Cannot watch for creation of an existing file","既存ファイルの作成は監視できません","이미 있는 파일의 생성은 감시할 수 없습니다";
    WatchMissing:"文件不存在，无法监听删除","Cannot watch for removal of a missing file","存在しないファイルの削除は監視できません","없는 파일의 삭제는 감시할 수 없습니다";
    WatchUnavailable:"文件不可用或超出项目范围","File unavailable or outside the workspace","ファイルにアクセスできないか、ワークスペース外です","파일을 사용할 수 없거나 작업 공간 밖에 있습니다";
    WatchDisabled:"当前会话不支持监听。","Watching is unavailable in this session.","このセッションでは監視を利用できません。","이 세션에서는 감시를 사용할 수 없습니다.";
    WatchUsage:"请输入项目内的普通文件路径或 1 秒至 24 小时的时长，例如 /watch change build.log 或 /watch after 10m。可用 /watch list 查看编号。","Use a project file or a duration from 1 second to 24 hours, e.g. /watch change build.log or /watch after 10m. Find IDs with /watch list.","プロジェクト内の通常ファイルか、1 秒から 24 時間までの時間を指定してください。例 /watch change build.log、/watch after 10m。番号は /watch list で確認できます。","프로젝트 파일이나 1초에서 24시간 사이의 시간을 입력하세요. 예를 들어 /watch change build.log 또는 /watch after 10m. 번호는 /watch list로 확인하세요.";
    LoopImplement:"实现","Implement","実装","구현";
    LoopReview:"审查","Review","レビュー","검토";
    LoopRound:"第 {} 轮","Round {}","第 {} ラウンド","{}회차";
    CommandArgument:"输入命令参数","Enter command arguments","コマンドの引数を入力","명령 인수 입력";
    CommandGoal:"描述目标和验收条件","Describe the goal and how to verify it","目標と確認方法を入力","목표와 검증 방법 입력";
    CommandFile:"输入工作区相对路径，例如 build/report.txt","Enter a workspace path, e.g. build/report.txt","相対パスを入力（例 build/report.txt）","작업 공간 상대 경로 입력 (예시 build/report.txt)";
    RemoveCommand:"移除命令，保留正文","Remove command and keep text","コマンドを外して本文を残す","명령을 제거하고 내용 유지";
    LoopCommand:"反复实现和审查改动，直到达成目标。/loop <目标>","Repeat implementation and review. /loop <goal>","実装とレビューを繰り返す。/loop <目標>","목표 달성까지 구현과 검토 반복. /loop <목표>";
    UsageCommand:"按模型查看 Token 用量","View token usage by model","モデル別のトークン使用量を表示","모델별 토큰 사용량 보기";
    CommandKeys:"↑ ↓ 选择   ·   Tab 补全   ·   Esc 关闭","↑ ↓ select   ·   Tab complete   ·   Esc dismiss","↑ ↓ 選択   ·   Tab 補完   ·   Esc 閉じる","↑ ↓ 선택   ·   Tab 완성   ·   Esc 닫기";
    MentionKeys:"↑ ↓ 选择   ·   Tab / Enter 插入   ·   Esc 关闭","↑ ↓ select   ·   Tab / Enter insert   ·   Esc dismiss","↑ ↓ 選択   ·   Tab / Enter 挿入   ·   Esc 閉じる","↑ ↓ 선택   ·   Tab / Enter 삽입   ·   Esc 닫기";
    FindingFiles:"正在查找文件...","Finding files…","ファイルを検索中…","파일 찾는 중…";
    NoFiles:"没有匹配的文件","No matching files","該当するファイルなし","일치하는 파일 없음";
    Subagents:"子代理","Subagents","サブエージェント","하위 에이전트";
    NoSubagents:"暂无子代理","No subagents yet","サブエージェントはありません","아직 하위 에이전트가 없습니다";
    NoSubagentsHint:"主智能体分派任务后，可在这里查看进度和结果。","Tasks the main agent delegates will appear here.","メインエージェントが依頼したタスクの進捗と結果をここで確認できます。","주 에이전트가 위임한 작업의 진행 상황과 결과가 여기에 표시됩니다.";
    FinishedSubagents:"已结束","Finished","終了済み","종료됨";
    SubagentBlocked:"请先处理主会话中的请求","Respond in the session first","先にセッションのリクエストに回答してください","먼저 세션의 요청에 응답하세요";
    SubagentHint:"追问这个子代理…","Ask this subagent…","このサブエージェントに質問…","이 하위 에이전트에 질문…";
    MainAgent:"主智能体","Main agent","メインエージェント","주 에이전트";
    SubagentUser:"你","You","あなた","나";
    SubagentQueue:"排队发送","Queue","順番に送信","대기열에 추가";
    SubagentRedirect:"打断并发送","Interrupt and send","中断して送信","중단하고 보내기";
    AnswerHint:"输入其他回答","Type a different answer…","別の回答を入力…","다른 답변 입력…";
    AnswerText:"输入回答","Type your answer…","回答を入力…","답변 입력…";
    ConfirmChoice:"确认","Confirm","確定","확인";
    AnswerTooLong:"请缩短回答","Shorten your answer","回答を短くしてください","답변을 줄여 주세요";
    AnswerSelected:"已选择","Selected","選択済み","선택함";
    Answered:"已回答","Answered","回答済み","답변함";
    Latest:"回到最新消息","Jump to latest","最新のメッセージへ","최신 메시지로";
    More:"加载更多","More","さらに表示","더 보기";
    Running:"正在执行...","Working…","実行中…","실행 중…";
    ReplyFinished:"回答已完成","Reply complete","回答が完了しました","답변 완료";
    ReplyInterrupted:"回答已中断","Reply interrupted","回答が中断されました","답변 중단됨";
    Unread:"未读","Unread","未読","읽지 않음";
    Checklist:"任务清单","Checklist","タスク一覧","작업 목록";
    TodoDone:"已完成","Done","完了","완료";
    TodoActive:"进行中","In progress","進行中","진행 중";
    TodoPending:"待办","Pending","未着手","대기 중";
    TodoCancelled:"已取消","Cancelled","キャンセル済み","취소됨";
    Thought:"思考过程","Reasoning","推論過程","추론 과정";
    Thinking:"正在思考","Thinking","思考中","생각 중";
    Stopping:"正在停止...","Stopping…","停止中…","중지 중…";
    Stop:"停止","Stop","停止","중지";
    Reject:"拒绝","Reject","拒否","거부";
    Approve:"允许本次","Allow once","今回のみ許可","한 번 허용";
    Skip:"跳过","Skip","スキップ","건너뛰기";
    Skipped:"已跳过此问题","Question skipped","質問をスキップしました","질문을 건너뛰었습니다";
    Question:"提问","Question","質問","질문";
    End:"结束任务","End","終了","종료";
    Continue:"继续执行","Continue","続ける","계속";
    Answer:"回答","Reply","回答","답변";
    Send:"发送","Send","送信","전송";
    Keys:"Enter 发送   ·   Shift + Enter 换行","Enter to send   ·   Shift + Enter for a new line","Enter で送信   ·   Shift + Enter で改行","Enter 전송   ·   Shift + Enter 줄바꿈";
    Options:"↑ ↓ 选择","↑ ↓ Select","↑ ↓ 選択","↑ ↓ 선택";
    FileLoading:"正在打开文件...","Opening file…","ファイルを開いています…","파일 여는 중…";
    OpenWith:"打开方式…","Open with…","プログラムから開く…","연결 프로그램…";
    SaveBeforeOpen:"请先保存更改，再用其他应用打开","Save changes before opening in another app.","別のアプリで開く前に変更を保存してください。","다른 앱에서 열기 전에 변경 사항을 저장하세요.";
    EmptyAttachment:"空文件","Empty file","空のファイル","빈 파일";
    FolderLoading:"正在读取文件夹...","Loading folder…","フォルダを読み込み中…","폴더 불러오는 중…";
    UsageLoading:"正在读取用量记录...","Loading usage…","使用量を読み込み中…","사용량 불러오는 중…";
    WorkspacePathOnly:"请选择当前工作区内的文件或文件夹","Choose a file or folder in this workspace.","このワークスペース内のファイルかフォルダを選択してください。","현재 작업 공간의 파일이나 폴더를 선택하세요.";
    SymlinkUnsupported:"暂不支持符号链接，请直接打开工作区内的原文件或文件夹","Symbolic links aren’t supported. Open the original file or folder in this workspace.","シンボリックリンクには対応していません。ワークスペース内のリンク先を直接開いてください。","심볼릭 링크는 지원하지 않습니다. 작업 공간에서 원본 파일이나 폴더를 직접 여세요.";
    ExportFailed:"无法导出回答，请换个位置重试","Can’t export the answer. Try a different location.","回答を書き出せません。別の保存先を選択してください。","답변을 내보낼 수 없습니다. 다른 위치를 선택하세요.";
    ExportExists:"已有同名文件，请使用其他文件名","A file with this name already exists. Choose a different name.","同名のファイルがあります。別の名前を指定してください。","같은 이름의 파일이 있습니다. 다른 이름을 사용하세요.";
    ExportFolderMissing:"找不到保存位置，请重新选择文件夹","Save location not found. Choose another folder.","保存先が見つかりません。別のフォルダを選択してください。","저장 위치를 찾을 수 없습니다. 다른 폴더를 선택하세요.";
    ExportDenied:"无权写入此文件夹，请选择其他保存位置","Can’t write to this folder. Choose another location.","このフォルダに書き込めません。別の保存先を選択してください。","이 폴더에 쓸 수 없습니다. 다른 위치를 선택하세요.";
    AttachmentName:"无法识别文件路径，请重命名文件或所在文件夹后重试","Can’t read this path. Rename the file or folder and try again.","パスを認識できません。ファイル名またはフォルダ名を変更してください。","경로를 읽을 수 없습니다. 파일이나 폴더 이름을 변경하세요.";
    CopyImageFailed:"无法复制图片，请检查原图是否可用","Can’t copy the image. Check that the original is available.","画像をコピーできません。元の画像を確認してください。","이미지를 복사할 수 없습니다. 원본을 확인하세요.";
    NotesLoadFailed:"无法读取工作区记忆，请重新加载","Can’t read workspace notes. Reload and try again.","ワークスペースメモを読み込めません。再読み込みしてください。","작업 공간 메모를 읽을 수 없습니다. 다시 불러오세요.";
    NoteFileEmpty:"文件没有内容，请选择其他文件","This file is empty. Select another file.","ファイルが空です。別のファイルを選択してください。","빈 파일입니다. 다른 파일을 선택하세요.";
    BranchFailed:"无法创建分支，请重新打开会话后再试","Can’t create a branch. Reopen the session and try again.","分岐できません。セッションを開き直して再試行してください。","분기를 만들 수 없습니다. 세션을 다시 연 후 시도하세요.";
    SessionDeleteFailed:"未能完成删除，请检查会话列表后再试","Couldn’t finish deleting the session. Check the session list before retrying.","削除を完了できません。セッション一覧を確認して再試行してください。","삭제를 완료할 수 없습니다. 세션 목록을 확인한 후 다시 시도하세요.";
    WorkspaceDeleteFailed:"未能完成删除，请检查工作区和会话列表后再试","Couldn’t finish deleting the workspace. Check the workspace and sessions before retrying.","削除を完了できません。ワークスペースとセッション一覧を確認してください。","삭제를 완료할 수 없습니다. 작업 공간과 세션 목록을 확인하세요.";
    PickFolderFailed:"无法选择工作区，请重新选择文件夹","Can’t select the workspace. Choose the folder again.","ワークスペースを選択できません。フォルダを選び直してください。","작업 공간을 선택할 수 없습니다. 폴더를 다시 선택하세요.";
    PatchFailed:"无法读取文件差异，请检查 Git 仓库后重试","Can’t load changes. Check the Git repository and try again.","差分を取得できません。Git リポジトリを確認して再試行してください。","변경 사항을 읽을 수 없습니다. Git 저장소를 확인한 후 다시 시도하세요.";
    GitMissing:"无法启动 Git，请检查是否已安装 Git","Can’t start Git. Check that Git is installed.","Git を起動できません。インストールされているか確認してください。","Git을 시작할 수 없습니다. 설치 여부를 확인하세요.";
    NotRepository:"当前工作区不在 Git 仓库中，请打开仓库内的文件夹","This workspace isn’t in a Git repository. Open a workspace inside one.","Git リポジトリ内のワークスペースを開いてください。","Git 저장소 안에 있는 작업 공간을 여세요.";
    NoCommit:"当前分支还没有提交，首次提交后可查看差异","This branch has no commits yet. Changes are available after the first commit.","このブランチにはまだコミットがありません。初回コミット後に差分を確認できます。","이 브랜치에 커밋이 없습니다. 첫 커밋 후 변경 사항을 볼 수 있습니다.";
    TerminalFailed:"无法启动终端，请检查终端设置和工作区路径","Can’t start the terminal. Check your shell settings and workspace path.","端末を起動できません。シェル設定とワークスペースのパスを確認してください。","터미널을 시작할 수 없습니다. 셸 설정과 작업 공간 경로를 확인하세요.";
    TerminalBusy:"终端正忙，输入未发送。请稍后重试","Terminal busy. Input wasn’t sent. Try again later.","端末が処理中のため入力を送信できません。しばらくしてから再試行してください。","터미널이 사용 중이라 입력을 보내지 못했습니다. 잠시 후 다시 시도하세요.";
    TerminalClosed:"终端已断开，请重新启动终端","Terminal disconnected. Restart the terminal.","端末が切断されました。再起動してください。","터미널 연결이 끊어졌습니다. 터미널을 다시 시작하세요.";
    BrowserFailed:"无法打开网页，请检查网址或使用系统浏览器打开","Can’t open this page. Check the URL or open it in your default browser.","ページを開けません。URL を確認するか、既定のブラウザで開いてください。","페이지를 열 수 없습니다. 주소를 확인하거나 기본 브라우저에서 여세요.";
    UsageFailed:"无法读取用量记录，请稍后重试","Can’t load usage. Try again later.","使用量を読み込めません。しばらくしてから再試行してください。","사용량을 읽을 수 없습니다. 잠시 후 다시 시도하세요.";
    ErrorDetails:"查看错误详情","View error details","エラーの詳細を表示","오류 세부 정보 보기";
    NoticeDetails:"查看详情","View details","詳細を表示","세부 정보 보기";
    Details:"查看详情","Details","詳細","세부 정보";
    ErrorDetailsTitle:"错误详情","Error details","エラーの詳細","오류 세부 정보";
    NoticeDetailsTitle:"通知详情","Notification details","通知の詳細","알림 세부 정보";
    CopyOriginal:"复制原文","Copy original","原文をコピー","원문 복사";
    RemoteImageFailed:"无法加载图片，请检查网络连接和图片地址","Can’t load the image. Check your connection and the image URL.","画像を読み込めません。ネットワークと画像の URL を確認してください。","이미지를 불러올 수 없습니다. 네트워크와 이미지 주소를 확인하세요.";
    ImageOversize:"图片超过 10 MiB，无法预览","Images over 10 MiB can’t be previewed.","10 MiB を超える画像はプレビューできません。","10 MiB를 초과하는 이미지는 미리 볼 수 없습니다.";
    WorkspaceImageOnly:"只能预览当前工作区内的图片","Only images in this workspace can be previewed.","このワークスペース内の画像のみプレビューできます。","현재 작업 공간의 이미지만 미리 볼 수 있습니다.";
    EditsTooLarge:"编辑内容超过 256 KiB，请精简后再保存","Edits exceed 256 KiB. Shorten the text before saving.","編集内容が 256 KiB を超えています。短くしてから保存してください。","편집 내용이 256 KiB를 초과했습니다. 내용을 줄인 후 저장하세요.";
    CopyError:"复制完整错误信息","Copy full error","エラー全文をコピー","전체 오류 복사";
    PasteLine:"1 行","1 line","1 行","1줄";
    PasteLines:"{n} 行","{n} lines","{n} 行","{n}줄";
    SideChat:"侧边问答","Ask on the side","サイドで質問","옆에서 질문";
    OpenSidePage:"在完整页面中打开","Open as full page","ページで開く","전체 페이지로 열기";
    ParentChat:"返回主会话","Back to parent chat","元の会話に戻る","상위 대화로 돌아가기";
    SaveLinkFailed:"保存引用关系失败","Could not save the reference","引用の保存に失敗しました","인용을 저장하지 못했습니다";
    Quote:"引用","Quote","引用","인용";
    ExportAnswer:"导出 Markdown","Export Markdown","Markdown を書き出す","Markdown 내보내기";
    LoadImage:"加载图片","Load image","画像を読み込む","이미지 불러오기";
    Copied:"已复制","Copied","コピーしました","복사됨";
    Copy:"复制","Copy","コピー","복사";
    EditPaste:"展开编辑","Expand to edit","展開して編集","펼쳐서 편집";
    Heading:"标题层级","Heading level","見出しレベル","제목 수준";
    HeadingOne:"一级标题","Heading 1","見出し 1","제목 1";
    HeadingTwo:"二级标题","Heading 2","見出し 2","제목 2";
    HeadingThree:"三级标题","Heading 3","見出し 3","제목 3";
    Paragraph:"正文","Body text","本文","본문";
    Bold:"粗体","Bold","太字","굵게";
    Italic:"斜体","Italic","斜体","기울임꼴";
    Strikethrough:"删除线","Strikethrough","取り消し線","취소선";
    InlineCode:"行内代码","Inline code","インラインコード","인라인 코드";
    CodeBlock:"代码块","Code block","コードブロック","코드 블록";
    BlockQuote:"引用段落","Block quote","引用ブロック","인용 블록";
    BulletList:"无序列表","Bullet list","箇条書き","글머리 기호 목록";
    OrderedList:"有序列表","Numbered list","番号付きリスト","번호 매기기 목록";
    TaskList:"任务列表","Task list","タスクリスト","작업 목록";
    MarkdownSource:"编辑 Markdown 源码","Edit Markdown source","Markdown ソースを編集","Markdown 소스 편집";
    RichText:"返回富文本编辑","Return to rich text","リッチテキスト編集に戻る","서식 있는 텍스트 편집으로 돌아가기";
    ExpandComposer:"展开编辑器","Expand editor","エディターを展開","편집기 펼치기";
    CollapseComposer:"收起编辑器 (Esc)","Collapse editor (Esc)","エディターを折りたたむ (Esc)","편집기 접기 (Esc)";
    PreviousPage:"上一页","Previous","前へ","이전";
    NextPage:"下一页","Next","次へ","다음";
    Expand:"展开","Expand","展開","펼치기";
    Collapse:"收起","Collapse","折りたたむ","접기";
    Failed:"失败","Failed","失敗","실패";
    Stopped:"已停止","Stopped","停止済み","중지됨";
    Tool:"工具结果","Tool result","ツール結果","도구 결과";
    Attention:"待处理","Needs attention","要対応","확인 필요";
    NoAttention:"没有待回答的问题或未读的失败通知","No sessions need input or have unread failures","回答待ちや未読の失敗はありません","입력을 기다리거나 읽지 않은 실패가 있는 세션이 없습니다";
    Waiting:"等待回答","Needs input","入力待ち","입력 대기 중";

    Retry:"重试","Retry","再試行","다시 시도";
    ProviderName:"服务商","Provider","プロバイダー","제공업체";
    ActiveModel:"当前模型","Current model","使用中のモデル","현재 모델";
    AwaitingReply:"正在等待回复…","Waiting for a reply…","返信を待っています…","응답을 기다리는 중…";
    Review:"确认请求","Review request","リクエストを確認","요청 검토";
    AskQuestion:"请回答","Question","回答が必要です","답변 필요";
    FilterProviders:"搜索服务商","Search providers","プロバイダーを検索","제공업체 검색";
    ClearFilters:"清除筛选","Clear filters","絞り込みを解除","필터 지우기";
    NeedsEndpoint:"需填写服务地址","Endpoint required","接続先が必要です","서비스 주소 필요";
    FilterModels:"搜索或输入模型 ID","Search or enter a model ID","モデル ID を検索または入力","모델 ID 검색 또는 입력";
}

impl Locale {
    pub const ALL: [Self; 4] = [Self::Zh, Self::En, Self::Ja, Self::Ko];

    pub fn choose(self, condition: bool, yes: Key, no: Key) -> &'static str {
        self.get(if condition { yes } else { no })
    }

    pub fn view_images(self, count: usize) -> String {
        if count == 1 {
            return self.get(Key::ViewImage).into();
        }
        match self {
            Self::Zh => format!("查看 {count} 张"),
            Self::En => format!("View {count}"),
            Self::Ja => format!("{count} 枚表示"),
            Self::Ko => format!("{count}장 보기"),
        }
    }

    pub fn parse(tag: &str) -> Option<Self> {
        Some(match Language::parse(tag)? {
            Language::Zh => Self::Zh,
            Language::En => Self::En,
            Language::Ja => Self::Ja,
            Language::Ko => Self::Ko,
        })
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
    pub fn option_count(self, n: usize, range: Option<(usize, usize)>) -> String {
        if let Some((first, last)) = range {
            let label = match self {
                Self::Zh => "选项",
                Self::En => "Options",
                Self::Ja => "選択肢",
                Self::Ko => "선택지",
            };
            return if first == last {
                format!("{label} {first} / {n}")
            } else {
                format!("{label} {first}–{last} / {n}")
            };
        }
        match self {
            Self::Zh => format!("{n} 个选项"),
            Self::En if n == 1 => "1 option".into(),
            Self::En => format!("{n} options"),
            Self::Ja => format!("選択肢 {n} 件"),
            Self::Ko => format!("선택지 {n}개"),
        }
    }

    pub fn model_count(self, n: usize) -> String {
        match self {
            Self::Zh => format!("{n} 个模型"),
            Self::En if n == 1 => "1 model".into(),
            Self::En => format!("{n} models"),
            Self::Ja => format!("{n} 件のモデル"),
            Self::Ko => format!("모델 {n}개"),
        }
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
        match self {
            Self::Zh => format!("{n} {zh}前"),
            Self::En => format!("{n}{en}"),
            Self::Ja => format!("{n}{ja}"),
            Self::Ko => format!("{n}{ko}"),
        }
    }
    pub fn hidden_lines(self, n: u32) -> String {
        match self {
            Self::Zh => format!("已省略 {n} 行"),
            Self::En if n == 1 => "1 hidden line".into(),
            Self::En => format!("{n} hidden lines"),
            Self::Ja => format!("{n} 行を省略"),
            Self::Ko => format!("{n}줄 생략됨"),
        }
    }

    pub fn edited_files(self, n: usize) -> String {
        match self {
            Self::Zh => format!("已编辑 {n} 个文件"),
            Self::En if n == 1 => "Edited 1 file".into(),
            Self::En => format!("Edited {n} files"),
            Self::Ja => format!("{n} 個のファイルを編集"),
            Self::Ko => format!("파일 {n}개 편집"),
        }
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
    Diagnostic(Key, std::sync::Arc<str>),
    Original(String),
    Approval(String, String),
    HostApproval(Key, String),
    Limit(usize),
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
    pub fn details(&self) -> Option<std::sync::Arc<str>> {
        match self {
            Self::Diagnostic(_, details) => Some(details.clone()),
            _ => None,
        }
    }

    pub fn render(&self, lang: Locale) -> String {
        match self {
            Self::Local(key) | Self::Diagnostic(key, _) => lang.get(*key).into(),
            Self::Original(s) => s.clone(),
            Self::HostApproval(warning, body) => format!("{}\n{body}", lang.get(*warning)),
            Self::Approval(name, body) => match lang {
                Locale::Zh => format!("是否允许执行 {name}？\n{body}"),
                Locale::En => format!("Allow {name}?\n{body}"),
                Locale::Ja => format!("{name} を許可しますか？\n{body}"),
                Locale::Ko => format!("{name} 실행을 허용할까요?\n{body}"),
            },
            Self::Limit(n) => match lang {
                Locale::Zh => format!("已达 {n} 步上限。继续后最多再执行 {n} 步。是否继续？"),
                Locale::En => format!("Reached the step limit ({n}). Continue?"),
                Locale::Ja => format!("上限の {n} ステップに達しました。続けますか？"),
                Locale::Ko => format!("단계 한도({n})에 도달했습니다. 계속할까요?"),
            },
            Self::Process(thoughts, tools, messages, failed) => {
                let mut parts = Vec::new();
                if *thoughts > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{thoughts} 段思考"),
                        Locale::En if *thoughts == 1 => "1 reasoning step".into(),
                        Locale::En => format!("{thoughts} reasoning steps"),
                        Locale::Ja => format!("推論 {thoughts} 件"),
                        Locale::Ko => format!("추론 {thoughts}회"),
                    });
                }
                if *tools > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{tools} 次工具调用"),
                        Locale::En if *tools == 1 => "1 tool call".into(),
                        Locale::En => format!("{tools} tool calls"),
                        Locale::Ja => format!("ツール呼び出し {tools} 回"),
                        Locale::Ko => format!("도구 호출 {tools}회"),
                    });
                }
                if *messages > 0 {
                    parts.push(match lang {
                        Locale::Zh => format!("{messages} 条消息"),
                        Locale::En if *messages == 1 => "1 message".into(),
                        Locale::En => format!("{messages} messages"),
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
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn activity_counts_use_natural_english_plurals() {
        assert_eq!(
            Caption::Process(1, 2, 1, 0).render(Locale::En),
            "1 reasoning step · 2 tool calls · 1 message"
        );
        assert_eq!(
            Caption::Process(0, 1, 3, 1).render(Locale::En),
            "1 tool call · 3 messages · 1 failed"
        );
    }

    #[test]
    fn compact_sidebar_times() {
        assert_eq!(Locale::Zh.age(59), "刚刚");
        assert_eq!(Locale::En.age(60), "1m");
        assert_eq!(Locale::En.age(30 * 86400), "1mo");
        assert_eq!(Locale::Zh.age(30 * 86400), "1 个月前");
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
