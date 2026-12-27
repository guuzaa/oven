use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Language {
    Zh,
    En,
    Ja,
    Ko,
}

impl Language {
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
}

/// Suggested user action. Never a signal to replay a command automatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Recovery {
    CheckLocation,
    PreserveEdits,
    CheckPermissions,
    FreeSpace,
    RetryLater,
    CorrectInput,
    CheckSettings,
    CheckCredentials,
    CheckConnection,
    ReviewResults,
    CloseOtherSession,
    CheckRecords,
    ReviewDetails,
}

macro_rules! catalog {
    ($($name:ident => $recovery:ident, $zh:literal, $en:literal, $ja:literal, $ko:literal;)+) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Code {
            $($name,)+
            #[default]
            #[serde(other)]
            Unknown,
        }

        impl Code {
            pub fn recovery(self) -> Recovery {
                match self {
                    $(Self::$name => Recovery::$recovery,)+
                    Self::Unknown => Recovery::ReviewDetails,
                }
            }

            pub fn text(self, language: Language) -> &'static str {
                match self {
                    $(Self::$name => match language {
                        Language::Zh => $zh, Language::En => $en,
                        Language::Ja => $ja, Language::Ko => $ko,
                    },)+
                    Self::Unknown => Self::RequestFailed.text(language),
                }
            }
        }

        #[test]
        fn every_code_keeps_its_guidance_across_diagnostics_and_wire_formats() {
            for code in [$(Code::$name,)+] {
                for detail in ["", "authentication failed: secret", "request timeout", "cancelled", "任意诊断"] {
                    let report = crate::Report::new(code, detail);
                    let encoded = serde_json::to_vec(&report).unwrap();
                    let received: crate::Report = serde_json::from_slice(&encoded).unwrap();
                    assert_eq!(received.code(), code);
                    assert_eq!(received.code().recovery(), code.recovery());
                    for lang in [Language::Zh, Language::En, Language::Ja, Language::Ko] {
                        assert!(!code.text(lang).trim().is_empty());
                        assert_eq!(received.code().text(lang), code.text(lang));
                    }
                }
            }
        }
    }
}

catalog! {
    SessionClosing => RetryLater, "会话正在关闭，请稍后重新打开","Session closing. Open it again shortly.","セッションを閉じています。しばらくしてから開き直してください。","세션을 닫는 중입니다. 잠시 후 다시 여세요.";
    TaskCancelled => ReviewResults, "任务已取消，请先检查已完成的操作","Task cancelled. Check completed actions before continuing.","タスクをキャンセルしました。完了した操作を確認してください。","작업을 취소했습니다. 완료된 작업을 확인하세요.";
    IterationLimit => ReviewResults, "已达到任务执行次数上限，请检查执行结果再继续","Step limit reached. Check the results before continuing.","実行回数の上限に達しました。結果を確認してから続行してください。","실행 횟수 제한에 도달했습니다. 결과를 확인한 후 계속하세요.";
    OutputLimitInvalid => CheckSettings, "最大输出长度超出模型上限，请调低后重试","The output length exceeds the model limit. Lower it and try again.","最大出力長がモデルの上限を超えています。値を下げて再試行してください。","최대 출력 길이가 모델 한도를 초과합니다. 값을 낮춘 후 다시 시도하세요.";
    ImageContextFull => CorrectInput, "会话中的图片总大小已超过 32 MiB，请压缩会话或新建会话","Images in this session exceed 32 MiB. Compact the session or start a new one.","画像の合計が32 MiBを超えました。セッションを要約するか、新規作成してください。","세션의 이미지가 32 MiB를 초과합니다. 세션을 압축하거나 새로 시작하세요.";
    ConfigSaveFailed => CheckSettings, "设置未保存，请检查配置文件的写入权限","Settings weren’t saved. Check write access to the configuration file.","設定を保存できません。設定ファイルの書き込み権限を確認してください。","설정을 저장하지 못했습니다. 구성 파일의 쓰기 권한을 확인하세요.";
    SessionSaveFailed => ReviewResults, "会话记录未能完整保存，请先保留重要内容","Couldn’t save the full session. Keep a copy of important content.","セッションを完全に保存できませんでした。重要な内容をコピーしてください。","세션 전체를 저장하지 못했습니다. 중요한 내용을 복사하세요.";
    SessionElsewhere => CheckLocation, "此会话来自其他工作区，请先确认当前工作区","This session started elsewhere. Check the current workspace before continuing.","別のワークスペースで開始したセッションです。現在のワークスペースを確認してください。","다른 작업 공간에서 시작한 세션입니다. 현재 작업 공간을 확인하세요.";
    CredentialMissing => CheckCredentials, "请先为当前服务商设置 API 密钥","Set an API key for the current provider.","現在のプロバイダの API キーを設定してください。","현재 제공업체의 API 키를 설정하세요.";
    ReplyEmpty => RetryLater, "模型没有返回内容，请稍后重试","The model returned no answer. Try again later.","モデルから回答がありません。しばらくしてから再試行してください。","모델이 응답하지 않았습니다. 잠시 후 다시 시도하세요.";
    ReplyCutOff => CheckSettings, "回复已达输出上限，请提高最大输出限制或分步提问","The reply reached the output limit. Increase the limit or ask in smaller steps.","回答が出力上限に達しました。上限を増やすか、質問を分けてください。","출력 한도에 도달했습니다. 한도를 늘리거나 질문을 나누세요.";
    ImageMissing => CheckLocation, "图片不可用","Image unavailable","画像を表示できません","이미지를 표시할 수 없습니다";
    FileMissing => CheckLocation, "找不到文件，请检查文件是否已移动或删除","File not found. Check if it was moved or deleted.","ファイルが見つかりません。移動または削除されていないか確認してください。","파일을 찾을 수 없습니다. 이동하거나 삭제했는지 확인하세요.";
    FolderMissing => CheckLocation, "找不到文件夹，请检查文件夹是否已移动或删除","Folder not found. Check if it was moved or deleted.","フォルダが見つかりません。移動または削除されていないか確認してください。","폴더를 찾을 수 없습니다. 이동하거나 삭제했는지 확인하세요.";
    FileOpenFailed => CheckLocation, "无法打开文件，请稍后重试","Can’t open the file. Try again later.","ファイルを開けません。しばらくしてから再試行してください。","파일을 열 수 없습니다. 잠시 후 다시 시도하세요.";
    FolderOpenFailed => CheckLocation, "无法读取文件夹，请刷新后重试","Can’t read the folder. Refresh and try again.","フォルダを読み込めません。更新して再試行してください。","폴더를 읽을 수 없습니다. 새로 고친 후 다시 시도하세요.";
    AttachmentMissing => CheckLocation, "找不到附件，请重新选择文件","Attachment not found. Select the file again.","添付ファイルが見つかりません。選び直してください。","첨부 파일을 찾을 수 없습니다. 파일을 다시 선택하세요.";
    NoDirectory => CheckLocation, "工作区目录不可用，请检查文件夹是否已移动或删除","Workspace folder is unavailable","ワークスペースフォルダを利用できません","작업 공간 폴더를 사용할 수 없습니다";
    NoStore => CheckLocation, "找不到会话保存位置，请检查用户目录","Session storage is unavailable","セッションの保存先が見つかりません","세션 저장소를 찾을 수 없습니다";
    OriginalMissing => PreserveEdits, "找不到原文件，未保存更改。请先复制编辑内容","Original file missing. Changes weren’t saved. Copy your edits first.","元のファイルが見つからず保存できません。編集内容をコピーしてください。","원본 파일이 없어 저장하지 못했습니다. 편집 내용을 먼저 복사하세요.";
    FileSaveFailed => PreserveEdits, "无法保存文件，请先复制编辑内容，再重试","Can’t save the file. Copy your edits before retrying.","保存できません。編集内容をコピーしてから再試行してください。","저장할 수 없습니다. 편집 내용을 복사한 후 다시 시도하세요.";
    SaveDenied => PreserveEdits, "无权保存文件，请检查文件和所在文件夹的写入权限","Can’t save. Check write access to the file and its folder.","ファイルとフォルダの書き込み権限を確認してください。","파일과 폴더의 쓰기 권한을 확인하세요.";
    NoteSaveFailed => PreserveEdits, "无法保存工作区记忆，请先复制编辑内容，再重试","Can’t save the note. Copy your edits before retrying.","メモを保存できません。編集内容をコピーしてから再試行してください。","메모를 저장할 수 없습니다. 편집 내용을 복사한 후 다시 시도하세요.";
    NoteChanged => PreserveEdits, "记忆已更改或不可用。请先复制编辑内容，取消编辑后重新加载","This note changed. Copy your edits, cancel and reload.","元の内容が変更されました。編集内容をコピーし、キャンセルして再読み込みしてください。","원본이 변경되었습니다. 수정 내용을 복사하고 취소한 후 다시 불러오세요.";
    ReadDenied => CheckPermissions, "无权读取文件，请检查文件权限","Can’t read the file. Check its permissions.","ファイルの読み取り権限を確認してください。","파일 읽기 권한을 확인하세요.";
    FolderDenied => CheckPermissions, "无权读取文件夹，请检查文件夹权限","Can’t read the folder. Check its permissions.","フォルダの読み取り権限を確認してください。","폴더 읽기 권한을 확인하세요.";
    AccessDenied => CheckPermissions, "没有访问权限，请检查文件或文件夹的权限","Access denied. Check file and folder permissions.","ファイルまたはフォルダのアクセス権を確認してください。","파일 또는 폴더의 접근 권한을 확인하세요.";
    StorageFull => FreeSpace, "存储空间不足，请清理空间后重试","Not enough space. Free up space and try again.","空き容量が不足しています。容量を確保して再試行してください。","저장 공간이 부족합니다. 공간을 확보한 후 다시 시도하세요.";
    OperationTimedOut => RetryLater, "操作超时，请稍后重试","The operation timed out. Try again later.","タイムアウトしました。しばらくしてから再試行してください。","시간이 초과되었습니다. 잠시 후 다시 시도하세요.";
    ServiceBusy => RetryLater, "服务繁忙，请稍后重试","Service busy. Try again later.","サービスが混み合っています。しばらくしてから再試行してください。","서비스가 사용 중입니다. 잠시 후 다시 시도하세요.";
    RequestTimeout => RetryLater, "请求超时，请检查网络连接后重试","Request timed out. Check your connection and try again.","リクエストがタイムアウトしました。ネットワーク接続を確認して再試行してください。","요청 시간이 초과되었습니다. 네트워크 연결을 확인한 후 다시 시도하세요.";
    RegularFileOnly => CorrectInput, "请选择普通文件","Select a regular file.","通常のファイルを選択してください。","일반 파일을 선택하세요.";
    ImageCountLimit => CorrectInput, "每条消息最多添加 4 张图片，请减少图片数量","Attach up to 4 images per message.","画像は1メッセージにつき4枚までです。","메시지당 이미지를 최대 4개까지 첨부하세요.";
    ImageSizeLimit => CorrectInput, "单张图片不能超过 10 MiB，请压缩后再添加","Compress each image to 10 MiB or less.","画像を1枚あたり10 MiB以下に圧縮してください。","이미지를 각각 10 MiB 이하로 압축하세요.";
    ImageTotalLimit => CorrectInput, "图片总大小不能超过 20 MiB，请减少或压缩图片","Remove or compress images to stay within 20 MiB total.","画像を減らすか圧縮して合計20 MiB以下にしてください。","이미지를 줄이거나 압축해 합계를 20 MiB 이하로 맞추세요.";
    ImageDimensions => CorrectInput, "请将图片缩小到 2,400 万像素以内，宽和高均不能超过 16,384 像素","Resize to at most 24 MP and 16,384 pixels per side.","2,400万画素以内、各辺16,384ピクセル以内に縮小してください。","2,400만 화소 이하, 각 변 16,384픽셀 이하로 줄이세요.";
    ImageFormat => CorrectInput, "请选择静态 PNG 或 JPEG 图片","Choose a still PNG or JPEG image.","静止画のPNGまたはJPEGを選択してください。","정지 PNG 또는 JPEG 이미지를 선택하세요.";
    AttachmentFailed => CorrectInput, "无法添加附件，请重新选择文件","Can’t add the attachment. Select the file again.","添付できません。ファイルを選び直してください。","첨부할 수 없습니다. 파일을 다시 선택하세요.";
    NoteNeedsSummary => CorrectInput, "请输入摘要","Enter a summary.","概要を入力してください。","요약을 입력하세요.";
    NoteSummaryLimit => CorrectInput, "摘要仅限一行，最多 120 个字符","Use one line and up to 120 characters for the summary.","概要は 1 行、120 文字以内で入力してください。","요약은 한 줄로 120자 이내로 입력하세요.";
    NoteBodyLimit => CorrectInput, "正文最多可输入 4,000 个字符，请精简后再保存","Shorten the note to 4,000 characters or fewer before saving.","本文を 4,000 文字以内にしてから保存してください。","본문을 4,000자 이내로 줄인 후 저장하세요.";
    MessageTooLong => CorrectInput, "消息过长，请精简内容或分多次发送","Message too long. Shorten it or send it in parts.","メッセージが長すぎます。短くするか分けて送信してください。","메시지가 너무 깁니다. 내용을 줄이거나 나누어 보내세요.";
    BranchMissing => CorrectInput, "所选消息已不可用，请重新选择消息","This message is no longer available. Choose another message.","選んだメッセージは利用できません。選び直してください。","선택한 메시지를 사용할 수 없습니다. 다른 메시지를 선택하세요.";
    InvalidConfig => CheckSettings, "无法加载配置，请检查配置文件的内容和格式","Can’t load settings. Check the configuration file and its format.","設定を読み込めません。設定ファイルの内容と形式を確認してください。","설정을 불러올 수 없습니다. 설정 파일의 내용과 형식을 확인하세요.";
    ModelUnavailable => CheckSettings, "模型不可用，请检查模型和服务商设置","Model unavailable. Check your model and provider settings.","モデルを利用できません。モデルとプロバイダの設定を確認してください。","모델을 사용할 수 없습니다. 모델과 제공업체 설정을 확인하세요.";
    ShortcutLoad => CheckSettings, "无法加载快捷键，请检查 keybindings.toml 文件","Cannot load shortcuts","ショートカットを読み込めません","단축키를 불러올 수 없습니다";
    CredentialRejected => CheckCredentials, "认证失败，请检查 API 密钥是否过期，并核对服务地址和权限","Authentication failed. Check whether your API key has expired and verify the endpoint and permissions.","認証に失敗しました。API キーの有効期限、接続先、権限を確認してください。","인증에 실패했습니다. API 키의 만료 여부와 서비스 주소, 접근 권한을 확인하세요.";
    ServiceUnreachable => CheckConnection, "无法连接服务，请检查网络连接和服务地址","Can’t reach the service. Check your connection and endpoint.","接続できません。ネットワークと接続先を確認してください。","서비스에 연결할 수 없습니다. 네트워크와 서비스 주소를 확인하세요.";
    ConnectionLost => ReviewResults, "会话连接已断开，任务可能已中断。请重新打开会话，先检查执行结果再重试","Connection lost. Work may have stopped. Reopen the session and check results before retrying.","接続が切れ、処理が中断された可能性があります。セッションを開き直し、結果を確認してから再試行してください。","연결이 끊어져 작업이 중단되었을 수 있습니다. 세션을 다시 열어 결과를 확인한 후 다시 시도하세요.";
    SessionLocked => CloseOtherSession, "会话正由其他窗口或终端使用，请先在那里关闭会话再重试","Close the session in the other window or terminal and try again.","別のウィンドウまたは端末でセッションを閉じてから再試行してください。","다른 창이나 터미널에서 세션을 닫은 후 다시 시도하세요.";
    UnsupportedRecord => CheckRecords, "当前版本不支持此记录格式，请使用兼容的 Oven 版本打开","This format isn’t supported. Open it with a compatible version of Oven.","この形式に対応するバージョンの Oven で開いてください。","이 형식을 지원하는 Oven 버전에서 여세요.";
    InvalidSession => CheckRecords, "会话记录不完整或格式有误，请检查会话文件","The session is incomplete or invalid. Check the session file.","セッションの内容または形式に問題があります。ファイルを確認してください。","세션 기록이 불완전하거나 형식이 잘못되었습니다. 파일을 확인하세요.";
    InvalidTrace => CheckRecords, "执行记录格式有误，请检查记录文件","Invalid trace format. Check the trace file.","実行記録の形式が正しくありません。ファイルを確認してください。","실행 기록 형식이 잘못되었습니다. 파일을 확인하세요.";
    ProjectUnknown => CheckRecords, "无法确定会话所属的工作区，未删除任何会话","Couldn’t identify the workspace. No sessions were deleted.","ワークスペースを特定できないため、セッションは削除されませんでした。","작업 공간을 확인할 수 없어 세션을 삭제하지 않았습니다.";
    SessionOpenFailed => ReviewDetails, "无法打开会话，请稍后重试","Can’t open the session. Try again later.","セッションを開けません。しばらくしてから再試行してください。","세션을 열 수 없습니다. 잠시 후 다시 시도하세요.";
    HistoryFailed => ReviewDetails, "无法读取会话列表，请重新打开工作区","Can’t load sessions. Reopen the workspace.","セッション一覧を読み込めません。ワークスペースを開き直してください。","세션 목록을 읽을 수 없습니다. 작업 공간을 다시 여세요.";
    RenameFailed => ReviewDetails, "无法重命名会话，请稍后重试","Can’t rename the session. Try again later.","セッション名を変更できません。しばらくしてから再試行してください。","세션 이름을 변경할 수 없습니다. 잠시 후 다시 시도하세요.";
    TraceFailed => ReviewDetails, "无法读取执行记录，请刷新后重试","Can’t load traces. Refresh and try again.","実行記録を読み込めません。更新して再試行してください。","실행 기록을 읽을 수 없습니다. 새로 고친 후 다시 시도하세요.";
    RequestFailed => ReviewDetails, "请求未完成，请检查当前状态后再试","Request incomplete. Check the current state before retrying.","リクエストが完了していません。現在の状態を確認してから再試行してください。","요청이 완료되지 않았습니다. 현재 상태를 확인한 후 다시 시도하세요.";
    NoteImportFailed => ReviewDetails, "无法导入工作区记忆，请重新选择文件","Can’t import this note. Select the file again.","メモを取り込めません。ファイルを選び直してください。","메모를 가져올 수 없습니다. 파일을 다시 선택하세요.";
    VisionUnavailable => CheckSettings, "当前模型不支持图片，请选择支持图片的模型","This model doesn’t support images. Choose a model that does.","画像に対応したモデルを選択してください。","이미지를 지원하는 모델을 선택하세요.";
    SessionFull => CorrectInput, "会话内容已超出模型上限，请压缩会话或新建会话","The conversation exceeds the model limit. Compact it or start a new session.","モデルの上限を超えました。セッションを要約するか、新規作成してください。","모델 한도를 초과했습니다. 세션을 요약하거나 새 세션을 시작하세요.";
    AgentBusy => RetryLater, "当前任务尚未完成，请稍后重试","Wait for the current task to finish and try again.","現在のタスクが完了してから再試行してください。","현재 작업이 끝난 후 다시 시도하세요.";
}
