//! Private desktop session messages. The page never receives a host RPC interface.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum BrowserAction {
    Navigate { url: String },
    Snapshot,
    Click { r#ref: String },
    Fill { r#ref: String, value: String },
    Select { r#ref: String, value: String },
    Scroll { delta: i32 },
    Wait { text: String },
    Back,
    Forward,
    Reload,
    Console,
    Network,
    Style { r#ref: String },
    Screenshot,
    Tabs,
    NewTab { url: String },
    SwitchTab { tab: u32 },
    CloseTab { tab: u32 },
    Upload { r#ref: String },
    Download { r#ref: String },
    Pointer { x: u32, y: u32 },
    Press { key: String },
}

#[derive(Clone, Serialize, Deserialize)]
pub enum BrowserOutput {
    Text(String),
    Png(String),
}

pub type BrowserResult = Result<BrowserOutput, String>;
