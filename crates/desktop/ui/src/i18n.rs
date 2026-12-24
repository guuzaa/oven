//! Compile-time multilingual catalog. Only the presentation layer resolves text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Locale {
    Zh,
    En,
    Ja,
    Ko,
}
impl gpui::Global for Locale {}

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
    BrowserHint:"这些设置适用于所有桌面会话。您可以随时在浏览器中暂停控制","These settings apply to all desktop sessions. Pause control anytime in the browser.","すべてのデスクトップセッションに適用されます。ブラウザでいつでも操作を一時停止できます。","모든 데스크톱 세션에 적용됩니다. 브라우저에서 언제든지 제어를 일시 중지할 수 있습니다.";
    BrowserUse:"允许智能体使用浏览器","Allow browser control","ブラウザ操作を許可","브라우저 제어 허용";
    BrowserUseHint:"智能体可请求读取和操作工作台中的网页。关闭后仍可手动浏览","Let the agent request access to the workbench browser. You can still browse manually when this is off.","エージェントがワークベンチのブラウザ操作を要求できます。オフでも手動で閲覧できます。","에이전트가 작업대 브라우저에 접근을 요청할 수 있습니다. 꺼도 직접 탐색할 수 있습니다.";
    BrowserScreenshots:"页面截图","Screenshots","スクリーンショット","스크린샷";
    BrowserScreenshotsHint:"每次向视觉模型发送页面可见区域的截图前，都会请您确认","Ask before sending each visible page capture to a vision model.","表示領域を視覚モデルに送信する前に毎回確認します。","화면을 비전 모델로 전송할 때마다 확인합니다.";
    BrowserFiles:"文件上传和下载","Uploads and downloads","アップロードとダウンロード","파일 업로드 및 다운로드";
    BrowserFilesHint:"在系统对话框中选择要上传的文件或下载位置","Choose upload files and download destinations in system dialogs.","システムダイアログでファイルと保存先を選択します。","시스템 대화상자에서 파일과 저장 위치를 직접 선택합니다.";
    BrowserDiagnostics:"调试信息","Diagnostics","診断情報","진단 정보";
    BrowserDiagnosticsHint:"允许读取控制台消息和资源请求耗时。这些信息可能包含隐私数据","Allow console messages and resource timings to be read. They may contain private data.","コンソールとリソースの読み込み時間を共有します。個人情報が含まれる場合があります。","콘솔 메시지와 리소스 요청 시간을 공유합니다. 개인정보가 포함될 수 있습니다.";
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
    UnsavedEdits:"有未保存的更改","Unsaved edits","未保存の変更","저장하지 않은 변경 사항";
    NoTasks:"暂无任务","No tasks yet","タスクはありません","작업 없음";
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
    MenuQuit:"退出 Oven","Quit Oven","Oven を終了","Oven 종료";
    MenuRecent:"打开最近工作区","Open Recent","最近のワークスペース","최근 작업 공간";
    AppMenu:"主菜单","Main menu","メインメニュー","기본 메뉴";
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
    MenuFront:"前置全部窗口","Bring All to Front","すべてを手前に移動","모두 앞으로 가져오기";
    MenuDocs:"Oven 使用指南","Oven Help","Oven ヘルプ","Oven 도움말";
    MenuReleases:"版本说明","Release Notes","リリースノート","릴리스 노트";
    MenuIssue:"反馈问题…","Report an Issue…","問題を報告…","문제 신고…";
    AddAttachment:"添加附件","Attach files","ファイルを添付","파일 첨부";
    FileReference:"仅发送相对路径","Relative path only","相対パスのみ送信","상대 경로만 전송";
    ExternalReference:"仅发送完整路径","Full path only","フルパスのみ送信","전체 경로만 전송";
    WorkspaceInUse:"请先在其他窗口或终端关闭正在写入的会话，再回到这里逐一打开只读会话，然后重试","Close the writing window or terminal, then switch back to the read-only session and retry.","書き込み中のウィンドウまたは端末を閉じ、読み取り専用のセッションに戻ってから再試行してください。","작성 중인 창이나 터미널을 닫고 읽기 전용 세션으로 돌아와 다시 시도하세요.";
    Plugins:"插件","Plugins","プラグイン","플러그인";
    NoPlugins:"此工作区没有插件","No plugins for this workspace","このワークスペースにはプラグインがありません","현재 작업 공간에 플러그인이 없습니다";
    Outline:"会话目录","Session outline","セッションの目次","세션 목차";
    ResizeSession:"拖动调整会话宽度","Drag to resize session","ドラッグしてセッションの幅を調整","드래그하여 세션 너비 조절";
    PluginApprovalHint:"在会话中输入 /plugins inspect <插件 ID> 查看源码和权限。启用后，Oven 会在本机保存对此版本的授权","Review the source and permissions before enabling a plugin. Oven remembers approval for this version on this device.","有効にする前にソースと権限を確認してください。このバージョンの承認は端末に保存されます。","사용하기 전에 소스와 권한을 확인하세요. 이 버전의 승인은 이 기기에 저장됩니다.";
    PluginRevocationHint:"如有其他已打开的客户端，请在其中运行 /plugins reload 以应用更改。","Run /plugins reload in other open clients to apply the change there.","ほかの起動中のクライアントには /plugins reload で反映されます。","이미 열려 있는 다른 클라이언트에서는 /plugins reload 를 실행해야 적용됩니다.";
    ConfirmPluginOff:"停用后将撤销本机对此版本的授权。确定停用？","Disabling this plugin revokes local approval for this version. Disable it?","このバージョンの端末上の承認を取り消します。無効にしますか？","이 버전에 대한 로컬 승인이 취소됩니다. 플러그인을 사용 중지할까요?";
    EnablePlugin:"批准并启用","Approve and enable","承認して有効にする","승인 후 사용";
    DisablePlugin:"停用","Disable","無効にする","사용 중지";
    InspectPlugin:"查看插件","Inspect plugin","プラグインを確認","플러그인 확인";
    Trace:"执行记录","Trace","実行履歴","실행 기록";
    Effort:"推理强度","Reasoning","推論の強度","추론 강도";
    GenericEffort:"通用推理强度","Reasoning (generic)","推論の強度（汎用）","일반 추론 강도";
    GenericEffortHint:"模型未列出可选的推理强度。服务商可能忽略此设置或拒绝请求","The model doesn’t list supported reasoning levels. The provider may ignore this setting or reject the request.","対応する推論の強度が不明です。この設定が無視されたり、リクエストが拒否されたりすることがあります。","모델이 지원하는 추론 강도를 알 수 없습니다. 제공업체가 이 설정을 무시하거나 요청을 거부할 수 있습니다.";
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
    NoteStart:"还没有工作区记忆。可导入工作区指令或参考资料","No workspace notes yet. Import workspace instructions or reference material.","ワークスペースメモはまだありません。指示や参考資料を取り込めます。","작업 공간 메모가 없습니다. 작업 공간 지침이나 참고 자료를 가져올 수 있습니다.";
    Image:"图片","Image","画像","이미지";
    ClosePreview:"关闭图片预览","Close image preview","画像プレビューを閉じる","이미지 미리보기 닫기";
    ImageCountLimit:"每条消息最多添加 4 张图片，请减少图片数量","Attach up to 4 images per message.","画像は1メッセージにつき4枚までです。","메시지당 이미지를 최대 4개까지 첨부하세요.";
    ImageSizeLimit:"单张图片不能超过 10 MiB，请压缩后再添加","Compress each image to 10 MiB or less.","画像を1枚あたり10 MiB以下に圧縮してください。","이미지를 각각 10 MiB 이하로 압축하세요.";
    ImageTotalLimit:"图片总大小不能超过 20 MiB，请减少或压缩图片","Remove or compress images to stay within 20 MiB total.","画像を減らすか圧縮して合計20 MiB以下にしてください。","이미지를 줄이거나 압축해 합계를 20 MiB 이하로 맞추세요.";
    ImageDimensions:"请将图片缩小到 2,400 万像素以内，宽和高均不能超过 16,384 像素","Resize to at most 24 MP and 16,384 pixels per side.","2,400万画素以内、各辺16,384ピクセル以内に縮小してください。","2,400만 화소 이하, 각 변 16,384픽셀 이하로 줄이세요.";
    ImageFormat:"请选择静态 PNG 或 JPEG 图片","Choose a still PNG or JPEG image.","静止画のPNGまたはJPEGを選択してください。","정지 PNG 또는 JPEG 이미지를 선택하세요.";
    ImageMissing:"图片不可用","Image unavailable","画像を表示できません","이미지를 표시할 수 없습니다";
    Importing:"正在添加附件...","Adding attachments…","ファイルを添付中…","첨부 파일 추가 중…";
    Cut:"剪切","Cut","切り取り","잘라내기";
    Paste:"粘贴","Paste","貼り付け","붙여넣기";
    Fork:"从这里创建分支","Branch from here","ここから分岐","여기서 분기";
    DeleteWorkspace:"删除此工作区的全部会话","Delete all workspace sessions","ワークスペースのすべてのセッションを削除","작업 공간 세션 삭제";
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
    NoteReview:"保存前请核对来源和内容。摘要最多 120 个字符，正文最多 4,000 个字符","Check the source and text before saving. The text can be up to 4,000 characters.","保存前に出典と本文を確認してください。本文は4,000文字以内です。","저장하기 전에 출처와 본문을 확인하세요. 본문은 4,000자까지 입력할 수 있습니다.";
    CompactNotes:"压缩会话并提取记忆","Summarize and extract notes","セッションを要約してメモを抽出","세션 요약 및 메모 추출";
    Compacting:"正在压缩上下文...","Compacting context…","コンテキストを圧縮中…","컨텍스트 압축 중…";
    ConfirmCompact:"使用当前模型生成摘要可能产生费用。原会话会保留，后续对话将使用摘要。已核实的信息可能存入工作区记忆。确定继续？","Summarizing this session with the current model may incur charges. You’ll continue from the summary and keep the original session. Oven may save verified details to workspace memory.","現在のモデルを呼び出すため、料金が発生する場合があります。元のセッションを残し、要約からセッションを続けます。確認済みの事実がワークスペースメモに保存される場合があります。","현재 모델을 호출하므로 비용이 발생할 수 있습니다. 기존 세션은 그대로 두고 요약을 바탕으로 세션을 이어갑니다. 확인된 작업 공간 정보는 작업 공간 메모에 저장될 수 있습니다.";
    CodeChanged:"相关代码已改动。请核对这条记忆，更新内容或标记为过期。","The code has changed. Update this note or mark it as outdated.","関連するコードが変わりました。メモを更新するか、古い情報としてマークしてください。","관련 코드가 변경되었습니다. 메모를 수정하거나 오래된 정보로 표시하세요.";
    CodeMatches:"关联文件与记录的版本一致。","Referenced files match the recorded revision.","関連ファイルは記録済みのバージョンと一致します。","관련 파일이 기록된 버전과 일치합니다.";
    CodeUnknown:"无法核对关联版本，请手动检查。","Could not compare the recorded revision. Review it manually.","バージョンを照合できません。手動で確認してください。","버전을 비교할 수 없습니다. 직접 확인하세요.";
    NoteAll:"全部","All","すべて","전체";
    NoteCurrent:"有效","Current","有効","유효";
    NoteSearch:"搜索 ID、摘要、正文或来源","Search ID, summary, text or source","ID、要約、本文、出典を検索","ID, 요약, 본문 또는 출처 검색";
    NoteSummary:"摘要","Summary","要約","요약";
    NoteBody:"正文","Note text","本文","본문";
    NoteSave:"保存","Save","保存","저장";
    NoteEmpty:"没有匹配的工作区记忆","No matching workspace notes","該当するメモがありません","일치하는 메모 없음";
    NoteBusy:"正在处理工作区记忆...","Updating workspace notes…","メモを更新中…","메모 업데이트 중…";
    NoteSource:"来源","Source","出典","출처";
    NoteOld:"已过期","Outdated","古い情報","오래된 정보";
    NoteExpire:"标记为过期","Mark as outdated","古い情報としてマーク","오래된 정보로 표시";
    NoteConfirm:"保存并标记为过期","Save and mark as outdated","保存して古い情報としてマーク","저장하고 오래된 정보로 표시";
    NoteChanged:"记忆已更改或不可用。请先复制编辑内容，取消编辑后重新加载","This note changed. Copy your edits, cancel and reload.","元の内容が変更されました。編集内容をコピーし、キャンセルして再読み込みしてください。","원본이 변경되었습니다. 수정 내용을 복사하고 취소한 후 다시 불러오세요.";
    About:"关于 Oven","About Oven","Oven について","Oven 정보";
    Slogan:"轻量设计，天生就快。","Lightweight by design. Fast by default.","軽量設計。はじめから高速。","가볍게 설계하고, 처음부터 빠르게.";
    Version:"版本","Version","バージョン","버전";
    CheckingUpdates:"正在检查更新...","Checking for updates…","アップデートを確認中…","업데이트 확인 중…";
    UpToDate:"已是最新版本","Up to date","最新バージョンです","최신 버전입니다";
    UpdateCheckFailed:"无法检查更新，请稍后重试","Update check failed","確認に失敗しました","업데이트 확인 실패";
    DownloadUpdate:"下载更新","Download update","アップデートをダウンロード","업데이트 다운로드";
    NoPackage:"暂无适用的安装包","No compatible package","対応パッケージがありません","호환 패키지 없음";
    DownloadingUpdate:"正在下载更新...","Downloading update","ダウンロード中","업데이트 다운로드 중";
    DownloadFailed:"无法下载或验证更新，请稍后重试","Download or verification failed","ダウンロードまたは検証に失敗しました","다운로드 또는 검증 실패";
    UpdateReady:"更新已下载","Update downloaded","ダウンロード完了","업데이트 다운로드 완료";
    SaveBeforeUpdate:"请先保存修改，再前往“关于 Oven”安装更新并重启。","Save your edits first, then restart from About Oven.","編集を保存してから「Oven について」で再起動してください。","편집 내용을 저장한 후 Oven 정보에서 다시 시작하세요.";
    RestartDetail:"重启会中断正在运行的任务。确定安装更新并重启 Oven？","Restarting interrupts running tasks. Install the update and restart Oven now?","実行中のタスクは中断されます。今すぐ更新して Oven を再起動しますか？","실행 중인 작업이 중단됩니다. 지금 업데이트를 설치하고 Oven을 다시 시작할까요?";
    RestartUpdate:"安装并重启","Restart and update","再起動して更新","다시 시작하여 업데이트";
    InstallingUpdate:"正在准备安装...","Preparing to install…","インストールの準備中…","설치 준비 중…";
    InstallFailed:"无法启动安装程序，请重试","Could not start installation","インストールを開始できません","설치를 시작할 수 없음";
    Website:"官方网站","Website","公式サイト","공식 웹사이트";
    Shortcuts:"快捷键","Keyboard shortcuts","キーボードショートカット","키보드 단축키";
    ShortcutNewline:"换行","New line","改行","줄 바꿈";
    ShortcutSearch:"搜索操作或按键","Search actions or keys","操作またはキーを検索","작업 또는 키 검색";
    ShortcutModified:"仅已修改","Modified only","変更済みのみ","변경된 항목만";
    ShortcutReset:"恢复默认","Reset","リセット","초기화";
    ShortcutAll:"全部重置","Reset all","すべてリセット","모두 초기화";
    ShortcutRecord:"请按下组合键，按 Esc 取消","Press keys or Esc to cancel","キーを押してください。Esc でキャンセル","키를 누르세요. Esc로 취소";
    ShortcutFind:"按键查找","Find by key","キーで検索","키로 찾기";
    ShortcutNone:"未绑定","Unbound","未割り当て","할당 안 됨";
    ShortcutTaken:"已用于","Used by","使用中","사용 중";
    ShortcutInvalid:"此组合不可用，请换一个","Unavailable for this action. Try another key.","このキーは使用できません","사용할 수 없는 키입니다";
    ShortcutReplace:"替换","Replace","置換","바꾸기";
    ShortcutSwap:"交换","Swap","入れ替え","교환";
    ShortcutDesktop:"桌面端","Desktop","デスクトップ","데스크톱";
    ShortcutTui:"在 TUI 中输入 /reload-keys 或重启后生效","Run /reload-keys in the TUI or restart it","TUI で /reload-keys を実行するか、再起動してください","TUI에서 /reload-keys 실행 또는 다시 시작";
    ShortcutBackup:"备份并重置","Back up and reset","バックアップしてリセット","백업 및 초기화";
    ShortcutRecover:"这会备份原文件并恢复默认键位。若文件无法解析，桌面端和 TUI 都会重置。","Back up the file and restore defaults. Invalid TOML requires resetting both clients.","バックアップして既定値に戻します。TOML が破損している場合は両方の設定をリセットします。","파일을 백업하고 초기화합니다. TOML 오류 시 두 클라이언트 모두 초기화됩니다.";
    ShortcutSelection:"选中文本","Selected text","選択したテキスト","선택한 텍스트";
    ShortcutReserved:"退出、审批和文本编辑等保留键不可修改","Exit, approval and standard editing keys are reserved","終了、承認、基本編集のキーは予約済みです","종료, 승인, 기본 편집 키는 예약되어 있습니다";
    ShortcutLoad:"无法加载快捷键，请检查 keybindings.toml 文件","Cannot load shortcuts","ショートカットを読み込めません","단축키를 불러올 수 없습니다";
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
    ShortcutPlugin:"填入插件操作","Fill plugin action","プラグイン操作を入力","플러그인 작업 입력";
    ShortcutMode:"切换模式","Cycle modes","モード切替","모드 전환";
    ShortcutSidebar:"切换工作区侧栏","Toggle workspace sidebar","ワークスペースのサイドバーを切り替え","작업 공간 사이드바 전환";
    ShortcutAlso:"同时将 Enter 改为换行","Use Enter for a new line too","Enter で改行する","Enter로 줄 바꿈";
    ShortcutResetConfirm:"此客户端的快捷键将全部恢复默认设置。确定重置？","Reset all shortcuts for this client?","このクライアントの全キーをリセットしますか？","이 클라이언트의 단축키를 모두 초기화할까요?";
    ShortcutSaved:"已保存","Saved","保存済み","저장됨";
    SettingsApp:"应用","App","アプリ","앱";
    SettingsAgent:"智能体","Agent","エージェント","에이전트";
    SearchFonts:"搜索字体","Search fonts","フォントを検索","글꼴 검색";
    NoFonts:"未找到匹配的字体","No matching fonts","一致するフォントはありません","일치하는 글꼴 없음";
    SearchSettings:"搜索设置","Search settings","設定を検索","설정 검색";
    ClearSettingsSearch:"清除设置搜索","Clear settings search","検索をクリア","설정 검색 지우기";
    NoSettings:"未找到匹配的设置","No matching settings","一致する設定はありません","일치하는 설정 없음";
    StartupGroup:"启动与会话","Startup and sessions","起動とセッション","시작 및 세션";
    InterfaceGroup:"界面与外观","Interface and appearance","画面と外観","인터페이스 및 테마";
    MessageGroup:"消息显示","Message display","メッセージ表示","메시지 표시";
    Brightness:"明暗模式","Appearance","外観モード","화면 모드";
    RequestGroup:"请求与重试","Requests and retries","リクエストと再試行","요청 및 재시도";
    ExecutionGroup:"执行与上下文","Execution and context","実行とコンテキスト","실행 및 컨텍스트";
    IterationsHint:"限制智能体在每轮任务中的执行步数","Limit the number of steps the agent can take per turn.","各ターンで実行できるステップ数を制限します。","한 턴에서 에이전트가 실행할 수 있는 단계 수를 제한합니다.";
    AutoSaved:"更改自动保存","Changes save automatically","変更は自動保存されます","변경 사항 자동 저장";
    SaveRequired:"更改后需保存","Save to apply changes","変更後に保存してください","변경 후 저장하세요";
    PendingChanges:"有未保存的更改","Unsaved changes","未保存の変更があります","저장하지 않은 변경 사항";
    ModifiedSetting:"已修改，恢复默认值","Modified. Reset to default","変更済み。既定値に戻す","변경됨. 기본값으로 재설정";
    BrowserAccess:"浏览器权限","Browser permissions","ブラウザの権限","브라우저 권한";
    BrowserPaused:"重新允许智能体控制浏览器后，将恢复以下权限设置","Re-enabling browser control restores the permissions below.","ブラウザ操作を再び許可すると、以下の権限が復元されます。","브라우저 제어를 다시 켜면 아래 권한 설정이 복원됩니다.";
    ModelManagement:"模型管理","Manage models","モデル管理","모델 관리";
    CurrentModel:"当前模型","Current model","現在のモデル","현재 모델";
    ShortcutEditing:"输入与编辑","Input and editing","入力と編集","입력 및 편집";
    ShortcutNavigation:"工作区与会话","Workspaces and sessions","ワークスペースとセッション","작업 공간 및 세션";
    General:"通用设置","General","一般設定","일반 설정";
    DefaultMode:"新会话的默认模式","Default session mode","新規セッションのモード","새 세션 모드";
    DefaultModeHint:"Ask 运行命令需逐次确认，Agent 和 Plan 可修改文件","Ask prompts per command. Agent and Plan can edit.","Ask はコマンドごとに確認。Agent と Plan は編集可","Ask는 명령마다 확인하며 Agent와 Plan은 편집 가능";
    AutoMode:"默认","Default","既定","기본";
    Appearance:"外观","Appearance","外観","테마";
    Light:"浅色","Light","ライト","라이트";
    Dark:"深色","Dark","ダーク","다크";
    System:"跟随系统","System","システム","시스템";
    DecreaseFont:"减小字号","Decrease font size","文字を小さくする","글꼴 크기 줄이기";
    IncreaseFont:"增大字号","Increase font size","文字を大きくする","글꼴 크기 늘리기";
    ColorTheme:"配色主题","Color theme","配色テーマ","색상 테마";
    Classic:"经典","Classic","クラシック","클래식";
    Bay:"海湾","Bay","入り江","바다";
    Pine:"松林","Pine","松林","소나무";
    Parchment:"羊皮纸","Parchment","羊皮紙","양피지";
    FontFamily:"界面字体","Interface font","画面のフォント","인터페이스 글꼴";
    FontSize:"消息字号","Message font size","メッセージの文字サイズ","메시지 글꼴 크기";
    SessionOnly:"仅调整会话消息的字号","Only session messages change size.","セッションの本文のみに適用されます。","세션 메시지 크기만 변경됩니다.";
    Steps:"任务步骤","Work steps","作業ステップ","작업 단계";
    FoldAfter:"回答结束后收起","Collapse after reply","回答後に折りたたむ","답변 후 접기";
    KeepOpen:"保持展开","Keep expanded","展開したまま","펼친 상태 유지";
    FoldedReplies:"步骤收起后显示","Replies when steps are collapsed","ステップを閉じたときの表示","단계를 접었을 때 표시";
    FinalOnly:"最终回复","Final reply","最後の回答","최종 답변";
    RestoreWindow:"启动时恢复上次会话","Reopen last session on startup","起動時に前回のセッションを開く","시작할 때 마지막 세션 다시 열기";
    AllReplies:"全部回复","All replies","すべての回答","모든 답변";
    Language:"界面语言","Language","表示言語","표시 언어";
    Mcp:"MCP 服务器","MCP servers","MCP サーバー","MCP 서버";
    Skills:"技能","Skills","スキル","스킬";
    SkillHint:"新技能从下次会话起生效。如有同名技能，优先使用工作区 .oven/skills 目录中的版本","New skills take effect in new sessions. A skill with the same name in the workspace’s .oven/skills folder takes priority.","新しいスキルは次のセッションから使えます。ワークスペースの .oven/skills に同名のスキルがある場合は、そちらが優先されます。","새 스킬은 다음 세션부터 쓸 수 있습니다. 작업 공간의 .oven/skills 폴더에 같은 이름의 스킬이 있으면 작업 공간 스킬이 우선합니다.";
    SkillName:"技能名称","Skill name","スキル名","스킬 이름";
    BadSkill:"请填写全部内容。名称只允许字母、数字、连字符和下划线","Complete all fields. Use letters, numbers, hyphens or underscores in names.","全項目を入力してください。名前には文字、数字、ハイフン、下線が使えます。","모든 항목을 입력하세요. 이름에는 문자, 숫자, 하이픈, 밑줄만 허용됩니다.";
    SkillExists:"已有同名技能目录。请换个名字","A skill folder with this name already exists. Choose another name.","同じ名前のスキルフォルダがあります。別の名前を入力してください。","같은 이름의 스킬 폴더가 있습니다. 다른 이름을 입력하세요.";
    AddSkill:"新建技能","Create skill","スキルを作成","스킬 만들기";
    McpHint:"这里只能编辑用户配置中的 [mcps]。清空后保存会移除本节的全部服务器","Edit the [mcps] section of your settings here. Clearing it and saving removes all servers in this section.","ここではユーザー設定の [mcps] だけを編集できます。空のまま保存すると、ここに登録したサーバーがすべて削除されます。","여기서는 사용자 설정의 [mcps]만 편집할 수 있습니다. 내용을 모두 지우고 저장하면 여기에 등록한 서버가 모두 삭제됩니다.";
    BadMcp:"请检查 TOML 格式。每个 [mcps.名称] 都要指定 command 或 url。地址须以 http:// 或 https:// 开头","Check the TOML syntax. Each [mcps.name] needs a command or a url starting with http:// or https://.","TOML の書式を確認してください。各 [mcps.名前] に command または url を指定します。url は http:// か https:// で始めてください。","TOML 문법을 확인하세요. 각 [mcps.이름]에 command 또는 url을 지정하세요. url은 http:// 또는 https://로 시작해야 합니다.";
    EditMcp:"高级配置 · TOML","Advanced · TOML","詳細設定 · TOML","고급 설정 · TOML";
    McpAdd:"添加服务器","Add server","サーバーを追加","서버 추가";
    McpIntro:"连接本地工具或远程服务。更改将在新会话中生效","Connect local tools or remote services. Changes apply to new sessions.","ローカルツールやリモートサービスに接続します。新しいセッションから適用されます。","로컬 도구나 원격 서비스를 연결합니다. 새 세션부터 적용됩니다.";
    McpEmpty:"尚未添加 MCP 服务器","No MCP servers yet","MCP サーバーはまだありません","아직 MCP 서버가 없습니다";
    McpLocal:"本地命令","Local command","ローカルコマンド","로컬 명령";
    McpRemote:"远程地址","Remote URL","リモート URL","원격 URL";
    McpName:"服务器名称","Server name","サーバー名","서버 이름";
    McpNameExample:"例如 docs","e.g. docs","例　docs","예시 docs";
    McpCommand:"启动命令","Command","起動コマンド","실행 명령";
    McpCommandExample:"例如 npx 或可执行文件路径","e.g. npx or an executable path","例　npx または実行ファイルのパス","예시 npx 또는 실행 파일 경로";
    McpArgs:"启动参数 (可选，每行一个)","Arguments (optional, one per line)","引数（任意、1 行に 1 つ）","인수 (선택 사항, 한 줄에 하나씩)";
    McpToml:"[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"","[mcps.docs]\ncommand = \"example\"";
    McpArgsExample:"例如 -y","e.g. -y","例　-y","예시 -y";
    McpUrl:"https://example.org/mcp","https://example.org/mcp","https://example.org/mcp","https://example.org/mcp";
    McpWorkspace:"工作区配置","Workspace settings","ワークスペース設定","작업 공간 설정";
    McpDuplicate:"已有同名服务器。请换个名字","A server already uses this name.","同じ名前のサーバーがあります。","같은 이름의 서버가 있습니다.";
    McpBadName:"请填写服务器名称","Enter a server name.","サーバー名を入力してください。","서버 이름을 입력하세요.";
    McpBadCommand:"启动命令只能写一行，请在“启动参数”中填写参数","Enter the command on one line. Put arguments in the Arguments field.","起動コマンドは 1 行で入力してください。引数は「引数」欄に入力します。","실행 명령은 한 줄로 입력하세요. 인수는 인수란에 따로 입력하세요.";
    McpBadUrl:"请输入完整的 HTTP 或 HTTPS 地址","Enter a full HTTP or HTTPS URL.","完全な HTTP または HTTPS URL を入力してください。","전체 HTTP 또는 HTTPS URL을 입력하세요.";
    McpRemove:"移除服务器","Remove server","サーバーを削除","서버 삭제";
    McpConfirm:"确认移除","Confirm removal","削除を確定","삭제 확인";
    McpAdvancedHint:"可在高级配置中编辑环境变量和请求头","Edit environment variables and headers in advanced settings.","環境変数とヘッダーは詳細設定で編集できます。","환경 변수 및 헤더는 고급 설정에서 편집하세요.";
    UserConfig:"用户配置","User configuration","ユーザー設定","사용자 설정";
    EditConfig:"打开配置文件","Open config file","設定ファイルを開く","설정 파일 열기";
    Reveal:"显示位置","Show in folder","フォルダで表示","폴더에서 보기";
    Reload:"重新加载","Reload","再読み込み","새로고침";
    Timeout:"请求超时 (秒)","Request timeout (seconds)","タイムアウト（秒）","요청 제한 시간(초)";
    Retries:"失败重试次数","Retry limit","再試行回数","재시도 횟수";
    Iterations:"每轮最大步数","Step limit per turn","1ターンの最大ステップ数","턴당 최대 단계 수";
    CompactThreshold:"上下文自动压缩比例","Context auto-compaction threshold","コンテキストの自動圧縮しきい値","컨텍스트 자동 압축 기준";
    CompactThresholdHint:"上下文用量达到设定比例时自动压缩。设为 0 可关闭","Compact when context usage reaches this percentage. Set to 0 to disable.","使用率がこの値に達すると自動圧縮します。0 で無効になります。","컨텍스트 사용률이 이 비율에 도달하면 자동으로 압축합니다. 0으로 설정하면 꺼집니다.";
    BadCompactThreshold:"请输入 0 到 100 之间的整数百分比","Enter a whole percentage from 0 to 100.","0 から 100 までの整数で割合を入力してください。","0에서 100 사이의 정수로 백분율을 입력하세요.";
    ConfigSaved:"已保存。新建会话后生效，当前会话不受影响","Saved. Changes apply to new sessions. Open sessions keep their current settings.","保存しました。変更は新しいセッションに適用されます。開いているセッションの設定は変わりません。","저장했습니다. 변경 사항은 새 세션부터 적용되며 현재 세션에는 영향을 주지 않습니다.";
    BadConfig:"无法读取配置，请打开 config.toml 检查","Cannot read settings. Check config.toml.","設定を読み込めません。config.toml を確認してください。","설정을 읽을 수 없습니다. config.toml을 확인하세요.";
    BadNumbers:"请输入整数。超时和步数至少为 1，重试次数可以为 0","Enter whole numbers. Timeout and step limit must be at least 1. Retries can be 0.","整数を入力してください。タイムアウトとステップ数は 1 以上、再試行回数は 0 以上です。","정수를 입력하세요. 제한 시간과 단계 수는 1 이상이어야 합니다. 재시도 횟수는 0으로 설정할 수 있습니다.";
    ConfigReloadWarning:"配置已在其他位置更改。重新加载会清除未保存的修改，请先记下修改的值","Settings changed elsewhere. Note your changes before reloading. Reloading discards unsaved edits.","設定が外部で変更されました。再読み込みすると未保存の変更が失われるため、先に変更内容を控えてください。","다른 곳에서 설정이 변경되었습니다. 다시 불러오면 저장하지 않은 변경 사항이 사라지므로 먼저 기록하세요.";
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
    ShowSidebar:"展开工作区侧栏","Show workspace sidebar","ワークスペースのサイドバーを表示","작업 공간 사이드바 표시";
    HideSidebar:"收起工作区侧栏","Hide workspace sidebar","ワークスペースのサイドバーを隠す","작업 공간 사이드바 숨기기";
    ShowWorkbench:"展开工作台","Show workbench","ワークベンチを表示","작업대 표시";
    HideWorkbench:"收起工作台","Hide workbench","ワークベンチを隠す","작업대 숨기기";
    WorkspaceActions:"工作区操作","Workspace actions","ワークスペース操作","작업 공간 메뉴";
    EditSend:"编辑并重新发送","Edit and resend","編集して再送信","수정 후 다시 보내기";
    CancelEdit:"取消编辑","Cancel edit","編集をキャンセル","수정 취소";
    ConfirmEdit:"重新发送","Resend","再送信","다시 보내기";
    EditHint:"重新发送将替换此消息并移除后续消息。已修改的文件不会回退","Resending replaces this message and removes later messages. File changes remain.","再送信するとメッセージが置き換わり、以降のメッセージが削除されます。ファイルの変更は残ります。","다시 보내면 이 메시지가 교체되고 이후 메시지가 삭제됩니다. 파일 변경 사항은 유지됩니다.";
    SessionActions:"会话操作","Session actions","セッション操作","세션 메뉴";
    Queued:"待发送","Queued","送信待ち","전송 대기";
    Unqueue:"取消排队","Remove from queue","送信待ちから削除","대기열에서 제거";
    RemoveAttachment:"移除附件","Remove attachment","添付ファイルを削除","첨부 파일 제거";
    NoModels:"暂无可用模型。请添加服务商或输入模型 ID","No models available. Add a provider or enter a model ID.","利用できるモデルがありません。プロバイダーを追加するか、モデル ID を入力してください。","사용할 수 있는 모델이 없습니다. 제공업체를 추가하거나 모델 ID를 입력하세요.";
    NoModelMatch:"未找到匹配的模型。可输入完整的模型 ID 切换模型","No matches. Enter the full model ID to switch.","該当するモデルがありません。モデル ID をすべて入力して切り替えられます。","일치하는 모델이 없습니다. 모델 ID 전체를 입력하면 전환할 수 있습니다.";
    Schedules:"定时任务","Scheduled tasks","スケジュール","예약 작업";
    ScheduleNew:"新建任务","New task","新規タスク","새 작업";
    ScheduleEmpty:"还没有定时任务","No scheduled tasks yet","スケジュールはありません","예약된 작업이 없습니다";
    ScheduleHint:"按本地时间在所选工作区新建会话，退出桌面后仍会运行。","Each run starts a new chat in this workspace, even after you quit Desktop. Times are local.","現地時間にこのワークスペースで新規チャットを開始します。アプリ終了後も実行されます。","현지 시간에 이 작업 공간에서 새 대화를 시작합니다. 앱 종료 후에도 실행됩니다.";
    ScheduleName:"任务名称","Task name","タスク名","작업 이름";
    SchedulePrompt:"任务指令","Instructions","指示","작업 지침";
    ScheduleOnce:"仅一次","Once","1 回のみ","한 번";
    ScheduleDaily:"每天","Daily","毎日","매일";
    ScheduleInterval:"固定间隔","Interval","間隔","반복 간격";
    ScheduleMinutes:"间隔（分钟）","Interval in minutes","間隔（分）","간격(분)";
    ScheduleWhen:"本地时间","Local time","現地時間","현지 시간";
    ScheduleInvalid:"请填写名称、指令和有效的执行时间","Enter a name, instructions and a valid future time or interval.","名前、指示、有効な実行時刻を入力してください","이름, 지침, 유효한 실행 시간을 입력하세요";
    ScheduleSave:"保存并启用","Save and enable","保存して有効化","저장 및 활성화";
    ScheduleDelete:"删除任务","Delete task","タスクを削除","작업 삭제";
    ScheduleEnable:"启用任务","Enable task","有効にする","작업 활성화";
    SchedulePause:"暂停任务","Pause task","一時停止","작업 일시 중지";
    SchedulePaused:"已暂停","Paused","一時停止中","일시 중지됨";
    ScheduleNext:"下次执行","Next run","次回","다음 실행";
    ScheduleNow:"立即运行","Run now","今すぐ実行","지금 실행";
    ScheduleSession:"查看会话","Open chat","チャットを開く","대화 열기";
    ScheduleInterrupted:"运行中断","Interrupted","中断","중단됨";
    Workspaces:"工作区","Workspaces","ワークスペース","작업 공간";

    QuickActions:"快捷操作","Quick actions","クイック操作","빠른 작업";
    SearchLabel:"搜索","Search","検索","검색";
    Search:"搜索工作区或会话","Search workspaces and sessions","ワークスペースやセッションを検索","작업 공간 및 세션 검색";
    NoMatch:"未找到匹配的工作区或会话","No matching workspaces or sessions","該当する項目がありません","검색 결과 없음";
    LoadingSession:"正在加载会话...","Loading session…","セッションを読み込み中…","세션 불러오는 중…";
    Opening:"正在打开工作区...","Opening workspace…","ワークスペースを開いています…","작업 공간 여는 중…";
    NoDirectory:"工作区目录不可用，请检查文件夹是否已移动或删除","Workspace folder is unavailable","ワークスペースフォルダを利用できません","작업 공간 폴더를 사용할 수 없습니다";
    NoStore:"找不到会话保存位置，请检查用户目录","Session storage is unavailable","セッションの保存先が見つかりません","세션 저장소를 찾을 수 없습니다";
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
    WindowLimit:"上下文窗口 (Token)","Context window (tokens)","コンテキスト長（トークン）","컨텍스트 크기(토큰)";
    OutputLimit:"最大输出 (Token)","Max output (tokens)","最大出力（トークン）","최대 출력(토큰)";
    ReservedProvider:"这个名称已被内置服务商占用。请从列表中选择它，或换个名称","This name belongs to a built-in provider. Select it from the list or use another name.","組み込みプロバイダーの名前です。一覧から選ぶか、別の名前を入力してください。","기본 제공업체의 이름입니다. 목록에서 선택하거나 다른 이름을 입력하세요.";
    InvalidModel:"请输入此服务商的模型 ID，不要包含空格","Enter a model ID for this provider without spaces.","スペースを含まないモデル ID を入力してください。","공백 없이 모델 ID를 입력하세요.";
    InvalidLimits:"Token 限制必须为正整数，最大输出不能超过上下文窗口","Token limits must be positive integers. Output cannot exceed the context window.","トークン上限は正の整数で、最大出力はコンテキスト長以下にしてください。","토큰 한도는 양의 정수여야 하며 최대 출력은 컨텍스트 크기를 초과할 수 없습니다.";
    SaveModel:"保存并使用","Save and use","保存して使用","저장 후 사용";
    SavedDefaults:"模型 ID 或服务地址留空时，沿用已保存的配置","Blank model and URL fields keep saved values.","モデルと URL は空欄にすると保存済みの値を使用します。","모델과 URL을 비워 두면 저장된 값을 사용합니다.";
    BaseUrl:"服务地址","Base URL","ベース URL","기본 URL";
    SetupHint:"桌面版和命令行共用此配置","The desktop app and CLI share these settings.","この設定はデスクトップアプリと CLI で共通です。","데스크톱 앱과 CLI에서 이 설정을 함께 사용합니다.";
    Provider:"例如 my-proxy","e.g. my-proxy","例：my-proxy","예: my-proxy";
    ApiCredential:"API 密钥","API key","API キー","API 키";
    Endpoint:"https://…/v1","https://…/v1","https://…/v1","https://…/v1";
    InvalidProvider:"请输入服务商名称，不能包含空格、/、: 或 =","Enter a provider name without spaces, /, : or =.","スペース、/、:、= を含まないプロバイダー名を入力してください。","공백, /, :, = 없이 제공업체 이름을 입력하세요.";
    CredentialRejected:"服务商拒绝了请求，请检查 API 密钥、服务地址和访问权限","The provider rejected the request. Check your API key, endpoint and permissions.","認証に失敗しました。API キー、接続先、権限を確認してください。","인증에 실패했습니다. API 키, 주소 및 권한을 확인하세요.";
    InvalidCredential:"请输入不含空格的 API 密钥","Enter an API key without spaces.","スペースを含まない API キーを入力してください。","공백 없이 API 키를 입력하세요.";
    AddUrl:"添加备用地址","Add alternate URL","予備の URL を追加","대체 URL 추가";
    ActivateUrl:"设为当前地址","Use this URL","この URL を使用","이 URL 사용";
    RemoveUrl:"移除地址","Remove URL","URL を削除","URL 삭제";
    DuplicateUrl:"该地址已经添加","This URL is already listed.","追加済みの URL です。","이미 추가된 URL입니다.";
    AlternateUrl:"备用地址 (仅手动切换)","Alternate URL (manual switch only)","予備の URL（手動切替のみ）","대체 URL (수동 전환만 가능)";
    InvalidUrl:"请填写有效的 HTTP 或 HTTPS 服务地址，不能包含查询参数或片段","Enter a valid HTTP or HTTPS base URL without a query or fragment.","クエリやフラグメントを含まない有効な HTTP または HTTPS URL を入力してください。","쿼리나 프래그먼트가 없는 유효한 HTTP 또는 HTTPS 주소를 입력하세요.";
    Connecting:"正在连接模型服务...","Connecting to provider…","プロバイダーに接続中…","제공업체에 연결 중…";
    WaitForTurn:"本轮结束后可保存","Save when the turn finishes","ターン終了後に保存できます","턴 종료 후 저장 가능";
    Save:"保存配置","Save settings","設定を保存","설정 저장";
    Settings:"模型设置","Model settings","モデル設定","모델 설정";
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
    UsageYear:"近一年","Last year","過去1年","최근 1년";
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
    TracePending:"还没有步骤执行完毕","No steps completed yet","完了したステップはありません","아직 완료된 단계가 없습니다";
    GitDiff:"Git 差异","Git diff","Git 差分","Git 차이";
    GitScope:"这里显示工作区中所有已跟踪文件相对 HEAD 的改动，也包括这次会话之外的修改。","Shows tracked files that differ from HEAD, including changes made outside this session.","ワークスペース内で Git が追跡しているファイルと HEAD との差分です。このセッション以外での変更も含みます。","작업 공간에서 Git이 추적하는 파일을 HEAD와 비교합니다. 이 세션 밖에서 수정한 내용도 포함됩니다.";
    GitLoading:"正在读取 Git 差异...","Reading Git diff…","Git 差分を読み込み中…","Git 차이 불러오는 중…";
    Changes:"文件变更","Changes","ファイルの変更","파일 변경 사항";
    NoChanges:"暂无文件变更","No changes yet","変更はまだありません","변경 사항 없음";
    Edit:"修改","Edit","編集","수정";
    NoDetail:"无详细内容","No details","詳細なし","세부 정보 없음";
    ChangesHint:"这里会按文件列出写入、修改和失败原因。","Writes, edits and errors appear here, grouped by file.","書き込みや編集の内容、失敗の原因をファイルごとに表示します。","파일별로 쓰기와 수정 내역, 실패 원인을 표시합니다.";
    Start:"今天想在 {workspace} 中做什么？","What would you like to do in {workspace} today?","今日は {workspace} で何をしますか？","오늘 {workspace}에서 무엇을 할까요?";
    AgentHelp:"直接执行任务，可以修改文件、运行命令","Runs tasks directly. Can edit files and run commands.","すぐに作業を始めます。ファイルの編集やコマンドの実行ができます。","바로 작업을 시작합니다. 파일을 수정하고 명령을 실행할 수 있습니다.";
    PlanHelp:"先列步骤，再跟踪进度。可以修改文件、运行命令","Lists the steps and tracks progress. Can edit files and run commands.","手順を整理し、進捗を記録します。ファイルの編集やコマンドの実行もできます。","작업 순서를 정하고 진행 상황을 기록합니다. 파일 수정과 명령 실행도 가능합니다.";
    AskHelp:"可读取文件并回答问题。每次运行命令前都会请您确认","Reads the workspace to answer questions. Asks before running commands.","ワークスペースを調べて質問に答えます。コマンドの実行前に許可を求めます。","작업 공간을 살펴보고 질문에 답합니다. 명령을 실행하기 전에 허락을 구합니다.";
    Draft:"描述任务，用 @ 引用文件","Describe a task or type @ to reference a file…","依頼内容を入力。@ でファイルを指定…","할 일을 입력하세요. @로 파일을 참조할 수 있습니다…";
    ManagePlugins:"查看和管理插件","View and manage plugins","プラグインを表示・管理","플러그인 보기 및 관리";
    CommandKeys:"↑ ↓ 选择   ·   Tab 补全   ·   Esc 关闭","↑ ↓ select   ·   Tab complete   ·   Esc dismiss","↑ ↓ 選択   ·   Tab 補完   ·   Esc 閉じる","↑ ↓ 선택   ·   Tab 완성   ·   Esc 닫기";
    MentionKeys:"↑ ↓ 选择   ·   Tab / Enter 插入   ·   Esc 关闭","↑ ↓ select   ·   Tab / Enter insert   ·   Esc dismiss","↑ ↓ 選択   ·   Tab / Enter 挿入   ·   Esc 閉じる","↑ ↓ 선택   ·   Tab / Enter 삽입   ·   Esc 닫기";
    FindingFiles:"正在查找文件...","Finding files…","ファイルを検索中…","파일 찾는 중…";
    NoFiles:"没有匹配的文件","No matching files","該当するファイルなし","일치하는 파일 없음";
    AnswerHint:"输入其他回答","Type a different answer…","別の回答を入力…","다른 답변 입력…";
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
    Recovering:"部分消息尚未收到，回复结束后会自动刷新","Part of the reply is missing. The session will refresh when the reply finishes.","返信の一部を受信できませんでした。返信が終わると自動で更新します。","답변 일부를 받지 못했습니다. 답변이 끝나면 자동으로 새로고침합니다.";
    WaitingModel:"等待模型响应","Waiting for model","モデルの応答待ち","모델 응답 대기 중";
    Thought:"思考过程","Reasoning","推論過程","추론 과정";
    Thinking:"正在思考","Thinking","思考中","생각 중";
    Generating:"正在回复","Writing a reply","返信を作成中","답변 작성 중";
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
    Options:"↑ ↓ 选择   ·   Enter 确认","↑ ↓ to select   ·   Enter to confirm","↑ ↓ 選択   ·   Enter 確定","↑ ↓ 선택   ·   Enter 확인";
    FileLoading:"正在打开文件...","Opening file…","ファイルを開いています…","파일 여는 중…";
    FolderLoading:"正在读取文件夹...","Loading folder…","フォルダを読み込み中…","폴더 불러오는 중…";
    UsageLoading:"正在读取用量记录...","Loading usage…","使用量を読み込み中…","사용량 불러오는 중…";
    FileMissing:"找不到文件，请检查文件是否已移动或删除","File not found. Check if it was moved or deleted.","ファイルが見つかりません。移動または削除されていないか確認してください。","파일을 찾을 수 없습니다. 이동하거나 삭제했는지 확인하세요.";
    FolderMissing:"找不到文件夹，请检查文件夹是否已移动或删除","Folder not found. Check if it was moved or deleted.","フォルダが見つかりません。移動または削除されていないか確認してください。","폴더를 찾을 수 없습니다. 이동하거나 삭제했는지 확인하세요.";
    OriginalMissing:"找不到原文件，未保存更改。请先复制编辑内容","Original file missing. Changes weren’t saved. Copy your edits first.","元のファイルが見つからず保存できません。編集内容をコピーしてください。","원본 파일이 없어 저장하지 못했습니다. 편집 내용을 먼저 복사하세요.";
    FileOpenFailed:"无法打开文件，请稍后重试","Can’t open the file. Try again later.","ファイルを開けません。しばらくしてから再試行してください。","파일을 열 수 없습니다. 잠시 후 다시 시도하세요.";
    FolderOpenFailed:"无法读取文件夹，请刷新后重试","Can’t read the folder. Refresh and try again.","フォルダを読み込めません。更新して再試行してください。","폴더를 읽을 수 없습니다. 새로 고친 후 다시 시도하세요.";
    FileSaveFailed:"无法保存文件，请先复制编辑内容，再重试","Can’t save the file. Copy your edits before retrying.","保存できません。編集内容をコピーしてから再試行してください。","저장할 수 없습니다. 편집 내용을 복사한 후 다시 시도하세요.";
    ReadDenied:"无权读取文件，请检查文件权限","Can’t read the file. Check its permissions.","ファイルの読み取り権限を確認してください。","파일 읽기 권한을 확인하세요.";
    FolderDenied:"无权读取文件夹，请检查文件夹权限","Can’t read the folder. Check its permissions.","フォルダの読み取り権限を確認してください。","폴더 읽기 권한을 확인하세요.";
    SaveDenied:"无权保存文件，请检查文件和所在文件夹的写入权限","Can’t save. Check write access to the file and its folder.","ファイルとフォルダの書き込み権限を確認してください。","파일과 폴더의 쓰기 권한을 확인하세요.";
    AccessDenied:"没有访问权限，请检查文件或文件夹的权限","Access denied. Check file and folder permissions.","ファイルまたはフォルダのアクセス権を確認してください。","파일 또는 폴더의 접근 권한을 확인하세요.";
    StorageFull:"存储空间不足，请清理空间后重试","Not enough space. Free up space and try again.","空き容量が不足しています。容量を確保して再試行してください。","저장 공간이 부족합니다. 공간을 확보한 후 다시 시도하세요.";
    OperationTimedOut:"操作超时，请稍后重试","The operation timed out. Try again later.","タイムアウトしました。しばらくしてから再試行してください。","시간이 초과되었습니다. 잠시 후 다시 시도하세요.";
    RegularFileOnly:"请选择普通文件","Select a regular file.","通常のファイルを選択してください。","일반 파일을 선택하세요.";
    WorkspacePathOnly:"请选择当前工作区内的文件或文件夹","Choose a file or folder in this workspace.","このワークスペース内のファイルかフォルダを選択してください。","현재 작업 공간의 파일이나 폴더를 선택하세요.";
    SymlinkUnsupported:"暂不支持符号链接，请直接打开工作区内的原文件或文件夹","Symbolic links aren’t supported. Open the original file or folder in this workspace.","シンボリックリンクには対応していません。ワークスペース内のリンク先を直接開いてください。","심볼릭 링크는 지원하지 않습니다. 작업 공간에서 원본 파일이나 폴더를 직접 여세요.";
    ExportFailed:"无法导出回答，请换个位置重试","Can’t export the answer. Try a different location.","回答を書き出せません。別の保存先を選択してください。","답변을 내보낼 수 없습니다. 다른 위치를 선택하세요.";
    ExportExists:"已有同名文件，请使用其他文件名","A file with this name already exists. Choose a different name.","同名のファイルがあります。別の名前を指定してください。","같은 이름의 파일이 있습니다. 다른 이름을 사용하세요.";
    ExportFolderMissing:"找不到保存位置，请重新选择文件夹","Save location not found. Choose another folder.","保存先が見つかりません。別のフォルダを選択してください。","저장 위치를 찾을 수 없습니다. 다른 폴더를 선택하세요.";
    ExportDenied:"无权写入此文件夹，请选择其他保存位置","Can’t write to this folder. Choose another location.","このフォルダに書き込めません。別の保存先を選択してください。","이 폴더에 쓸 수 없습니다. 다른 위치를 선택하세요.";
    AttachmentFailed:"无法添加附件，请重新选择文件","Can’t add the attachment. Select the file again.","添付できません。ファイルを選び直してください。","첨부할 수 없습니다. 파일을 다시 선택하세요.";
    AttachmentMissing:"找不到附件，请重新选择文件","Attachment not found. Select the file again.","添付ファイルが見つかりません。選び直してください。","첨부 파일을 찾을 수 없습니다. 파일을 다시 선택하세요.";
    AttachmentName:"无法识别文件路径，请重命名文件或所在文件夹后重试","Can’t read this path. Rename the file or folder and try again.","パスを認識できません。ファイル名またはフォルダ名を変更してください。","경로를 읽을 수 없습니다. 파일이나 폴더 이름을 변경하세요.";
    CopyImageFailed:"无法复制图片，请检查原图是否可用","Can’t copy the image. Check that the original is available.","画像をコピーできません。元の画像を確認してください。","이미지를 복사할 수 없습니다. 원본을 확인하세요.";
    NoteImportFailed:"无法导入工作区记忆，请重新选择文件","Can’t import this note. Select the file again.","メモを取り込めません。ファイルを選び直してください。","메모를 가져올 수 없습니다. 파일을 다시 선택하세요.";
    NotesLoadFailed:"无法读取工作区记忆，请重新加载","Can’t read workspace notes. Reload and try again.","ワークスペースメモを読み込めません。再読み込みしてください。","작업 공간 메모를 읽을 수 없습니다. 다시 불러오세요.";
    NoteSaveFailed:"无法保存工作区记忆，请先复制编辑内容，再重试","Can’t save the note. Copy your edits before retrying.","メモを保存できません。編集内容をコピーしてから再試行してください。","메모를 저장할 수 없습니다. 편집 내용을 복사한 후 다시 시도하세요.";
    NoteFileEmpty:"文件没有内容，请选择其他文件","This file is empty. Select another file.","ファイルが空です。別のファイルを選択してください。","빈 파일입니다. 다른 파일을 선택하세요.";
    NoteNeedsSummary:"请输入摘要","Enter a summary.","概要を入力してください。","요약을 입력하세요.";
    NoteSummaryLimit:"摘要仅限一行，最多 120 个字符","Use one line and up to 120 characters for the summary.","概要は 1 行、120 文字以内で入力してください。","요약은 한 줄로 120자 이내로 입력하세요.";
    NoteBodyLimit:"正文最多可输入 4,000 个字符，请精简后再保存","Shorten the note to 4,000 characters or fewer before saving.","本文を 4,000 文字以内にしてから保存してください。","본문을 4,000자 이내로 줄인 후 저장하세요.";
    SessionOpenFailed:"无法打开会话，请稍后重试","Can’t open the session. Try again later.","セッションを開けません。しばらくしてから再試行してください。","세션을 열 수 없습니다. 잠시 후 다시 시도하세요.";
    SessionLocked:"会话正由其他窗口或终端使用，请先在那里关闭会话再重试","Close the session in the other window or terminal and try again.","別のウィンドウまたは端末でセッションを閉じてから再試行してください。","다른 창이나 터미널에서 세션을 닫은 후 다시 시도하세요.";
    BranchMissing:"所选消息已不可用，请重新选择消息","This message is no longer available. Choose another message.","選んだメッセージは利用できません。選び直してください。","선택한 메시지를 사용할 수 없습니다. 다른 메시지를 선택하세요.";
    ProjectUnknown:"无法确定会话所属的工作区，未删除任何会话","Couldn’t identify the workspace. No sessions were deleted.","ワークスペースを特定できないため、セッションは削除されませんでした。","작업 공간을 확인할 수 없어 세션을 삭제하지 않았습니다.";
    UnsupportedRecord:"当前版本不支持此记录格式，请使用兼容的 Oven 版本打开","This format isn’t supported. Open it with a compatible version of Oven.","この形式に対応するバージョンの Oven で開いてください。","이 형식을 지원하는 Oven 버전에서 여세요.";
    InvalidSession:"会话记录不完整或格式有误，请检查会话文件","The session is incomplete or invalid. Check the session file.","セッションの内容または形式に問題があります。ファイルを確認してください。","세션 기록이 불완전하거나 형식이 잘못되었습니다. 파일을 확인하세요.";
    BranchFailed:"无法创建分支，请重新打开会话后再试","Can’t create a branch. Reopen the session and try again.","分岐できません。セッションを開き直して再試行してください。","분기를 만들 수 없습니다. 세션을 다시 연 후 시도하세요.";
    RenameFailed:"无法重命名会话，请稍后重试","Can’t rename the session. Try again later.","セッション名を変更できません。しばらくしてから再試行してください。","세션 이름을 변경할 수 없습니다. 잠시 후 다시 시도하세요.";
    SessionDeleteFailed:"未能完成删除，请检查会话列表后再试","Couldn’t finish deleting the session. Check the session list before retrying.","削除を完了できません。セッション一覧を確認して再試行してください。","삭제를 완료할 수 없습니다. 세션 목록을 확인한 후 다시 시도하세요.";
    WorkspaceDeleteFailed:"未能完成删除，请检查工作区和会话列表后再试","Couldn’t finish deleting the workspace. Check the workspace and sessions before retrying.","削除を完了できません。ワークスペースとセッション一覧を確認してください。","삭제를 완료할 수 없습니다. 작업 공간과 세션 목록을 확인하세요.";
    PickFolderFailed:"无法选择工作区，请重新选择文件夹","Can’t select the workspace. Choose the folder again.","ワークスペースを選択できません。フォルダを選び直してください。","작업 공간을 선택할 수 없습니다. 폴더를 다시 선택하세요.";
    HistoryFailed:"无法读取会话列表，请重新打开工作区","Can’t load sessions. Reopen the workspace.","セッション一覧を読み込めません。ワークスペースを開き直してください。","세션 목록을 읽을 수 없습니다. 작업 공간을 다시 여세요.";
    SessionElsewhere:"此会话来自其他工作区，请先确认当前工作区","This session started elsewhere. Check the current workspace before continuing.","別のワークスペースで開始したセッションです。現在のワークスペースを確認してください。","다른 작업 공간에서 시작한 세션입니다. 현재 작업 공간을 확인하세요.";
    InvalidConfig:"无法加载配置，请检查配置文件的内容和格式","Can’t load settings. Check the configuration file and its format.","設定を読み込めません。設定ファイルの内容と形式を確認してください。","설정을 불러올 수 없습니다. 설정 파일의 내용과 형식을 확인하세요.";
    PatchFailed:"无法读取文件差异，请检查 Git 仓库后重试","Can’t load changes. Check the Git repository and try again.","差分を取得できません。Git リポジトリを確認して再試行してください。","변경 사항을 읽을 수 없습니다. Git 저장소를 확인한 후 다시 시도하세요.";
    GitMissing:"无法启动 Git，请检查是否已安装 Git","Can’t start Git. Check that Git is installed.","Git を起動できません。インストールされているか確認してください。","Git을 시작할 수 없습니다. 설치 여부를 확인하세요.";
    NotRepository:"当前工作区不在 Git 仓库中，请打开仓库内的文件夹","This workspace isn’t in a Git repository. Open a workspace inside one.","Git リポジトリ内のワークスペースを開いてください。","Git 저장소 안에 있는 작업 공간을 여세요.";
    NoCommit:"当前分支还没有提交，首次提交后可查看差异","This branch has no commits yet. Changes are available after the first commit.","このブランチにはまだコミットがありません。初回コミット後に差分を確認できます。","이 브랜치에 커밋이 없습니다. 첫 커밋 후 변경 사항을 볼 수 있습니다.";
    TerminalFailed:"无法启动终端，请检查终端设置和工作区路径","Can’t start the terminal. Check your shell settings and workspace path.","端末を起動できません。シェル設定とワークスペースのパスを確認してください。","터미널을 시작할 수 없습니다. 셸 설정과 작업 공간 경로를 확인하세요.";
    TerminalBusy:"终端正忙，输入未发送。请稍后重试","Terminal busy. Input wasn’t sent. Try again later.","端末が処理中のため入力を送信できません。しばらくしてから再試行してください。","터미널이 사용 중이라 입력을 보내지 못했습니다. 잠시 후 다시 시도하세요.";
    TerminalClosed:"终端已断开，请重新启动终端","Terminal disconnected. Restart the terminal.","端末が切断されました。再起動してください。","터미널 연결이 끊어졌습니다. 터미널을 다시 시작하세요.";
    BrowserFailed:"无法打开网页，请检查网址或使用系统浏览器打开","Can’t open this page. Check the URL or open it in your default browser.","ページを開けません。URL を確認するか、既定のブラウザで開いてください。","페이지를 열 수 없습니다. 주소를 확인하거나 기본 브라우저에서 여세요.";
    TraceFailed:"无法读取执行记录，请刷新后重试","Can’t load traces. Refresh and try again.","実行記録を読み込めません。更新して再試行してください。","실행 기록을 읽을 수 없습니다. 새로 고친 후 다시 시도하세요.";
    InvalidTrace:"执行记录格式有误，请检查记录文件","Invalid trace format. Check the trace file.","実行記録の形式が正しくありません。ファイルを確認してください。","실행 기록 형식이 잘못되었습니다. 파일을 확인하세요.";
    UsageFailed:"无法读取用量记录，请稍后重试","Can’t load usage. Try again later.","使用量を読み込めません。しばらくしてから再試行してください。","사용량을 읽을 수 없습니다. 잠시 후 다시 시도하세요.";
    RequestFailed:"请求未完成，请稍后重试","The request didn’t finish. Try again later.","リクエストを完了できません。しばらくしてから再試行してください。","요청을 완료할 수 없습니다. 잠시 후 다시 시도하세요.";
    RequestTimeout:"请求超时，请检查网络连接后重试","Request timed out. Check your connection and try again.","リクエストがタイムアウトしました。ネットワーク接続を確認して再試行してください。","요청 시간이 초과되었습니다. 네트워크 연결을 확인한 후 다시 시도하세요.";
    ServiceBusy:"服务繁忙，请稍后重试","Service busy. Try again later.","サービスが混み合っています。しばらくしてから再試行してください。","서비스가 사용 중입니다. 잠시 후 다시 시도하세요.";
    ServiceUnreachable:"无法连接服务，请检查网络连接和服务地址","Can’t reach the service. Check your connection and endpoint.","接続できません。ネットワークと接続先を確認してください。","서비스에 연결할 수 없습니다. 네트워크와 서비스 주소를 확인하세요.";
    ModelUnavailable:"模型不可用，请检查模型和服务商设置","Model unavailable. Check your model and provider settings.","モデルを利用できません。モデルとプロバイダの設定を確認してください。","모델을 사용할 수 없습니다. 모델과 제공업체 설정을 확인하세요.";
    ConnectionLost:"会话连接已断开，任务可能已中断。请重新打开会话，先检查执行结果再重试","Connection lost. Work may have stopped. Reopen the session and check results before retrying.","接続が切れ、処理が中断された可能性があります。セッションを開き直し、結果を確認してから再試行してください。","연결이 끊어져 작업이 중단되었을 수 있습니다. 세션을 다시 열어 결과를 확인한 후 다시 시도하세요.";
    ErrorDetails:"查看错误详情","View error details","エラーの詳細を表示","오류 세부 정보 보기";
    RemoteImageFailed:"无法加载图片，请检查网络连接和图片地址","Can’t load the image. Check your connection and the image URL.","画像を読み込めません。ネットワークと画像の URL を確認してください。","이미지를 불러올 수 없습니다. 네트워크와 이미지 주소를 확인하세요.";
    ImageOversize:"图片超过 10 MiB，无法预览","Images over 10 MiB can’t be previewed.","10 MiB を超える画像はプレビューできません。","10 MiB를 초과하는 이미지는 미리 볼 수 없습니다.";
    WorkspaceImageOnly:"只能预览当前工作区内的图片","Only images in this workspace can be previewed.","このワークスペース内の画像のみプレビューできます。","현재 작업 공간의 이미지만 미리 볼 수 있습니다.";
    EditsTooLarge:"编辑内容超过 256 KiB，请精简后再保存","Edits exceed 256 KiB. Shorten the text before saving.","編集内容が 256 KiB を超えています。短くしてから保存してください。","편집 내용이 256 KiB를 초과했습니다. 내용을 줄인 후 저장하세요.";
    MessageTooLong:"消息过长，请精简内容或分多次发送","Message too long. Shorten it or send it in parts.","メッセージが長すぎます。短くするか分けて送信してください。","메시지가 너무 깁니다. 내용을 줄이거나 나누어 보내세요.";
    CopyError:"复制完整错误信息","Copy full error","エラー全文をコピー","전체 오류 복사";
    PasteLine:"1 行","1 line","1 行","1줄";
    PasteLines:"{n} 行","{n} lines","{n} 行","{n}줄";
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
    EditorKeys:"Enter 换行   ·   {send} 发送","Enter for a new line   ·   {send} to send","Enter で改行   ·   {send} で送信","Enter 줄바꿈   ·   {send} 전송";
    ExpandComposer:"展开编辑器","Expand editor","エディターを展開","편집기 펼치기";
    CollapseComposer:"收起编辑器 (Esc)","Collapse editor (Esc)","エディターを折りたたむ (Esc)","편집기 접기 (Esc)";
    PreviousPage:"上一页","Previous","前へ","이전";
    NextPage:"下一页","Next","次へ","다음";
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
    AskQuestion:"请回答","Question","回答が必要です","답변 필요";
    FilterProviders:"搜索全部服务商","Search all providers","すべてのプロバイダーを検索","모든 제공업체 검색";
    NeedsEndpoint:"需填写服务地址","Endpoint required","接続先が必要です","서비스 주소 필요";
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
