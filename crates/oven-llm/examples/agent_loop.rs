//! 一个带工具调用的流式 coding agent。
//!
//! 运行方式：
//! `DEEPSEEK_API_KEY=sk-xxx cargo run --example agent_loop -- "为这个项目补充 README"`
//!
//! 默认将当前目录视为工作区；可通过 `CODING_AGENT_ROOT` 限制 agent 可读写的根目录。

use std::sync::Arc;

use std::{
    env,
    error::Error,
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

use oven_llm::{
    CallOptions, Message, Provider, ProviderBuilder, ProviderName, ReasoningEffort, Request, Tool,
    complete_streaming,
};
use serde_json::{Value, json};

type ExampleResult<T> = Result<T, Box<dyn Error>>;

const MAX_FILE_BYTES: u64 = 64 * 1024;

#[tokio::main]
async fn main() -> ExampleResult<()> {
    let workspace_root = coding_workspace_root()?;
    let task = coding_task();
    let api_key = env::var("DEEPSEEK_API_KEY").unwrap_or_else(|_| "sk-placeholder".to_string());
    let provider = ProviderBuilder::completions()
        .provider_name(ProviderName::DeepSeek)
        .api_key(api_key)
        .build()?;

    println!(
        "coding workspace: {}",
        oven_host::display_path(&workspace_root)
    );
    println!("task: {task}");

    let mut request = Request::builder()
        .system(format!(
            "You are a careful coding agent. Your workspace root is {}. \
             Use read_file before changing a file. Use write_file only for files inside that root. \
             Make the requested change, then give a concise final summary.",
            oven_host::display_path(&workspace_root)
        ))
        .prompt(task)
        .set_tools(coding_tools())
        .build();
    let options = CallOptions::new("deepseek-v4-flash")
        .temperature(0.1)
        .reasoning_effort(ReasoningEffort::High);

    loop {
        let response = collect_streamed_response(provider.as_ref(), &request, &options).await?;
        println!("usage: {:?}", response.usage);

        // 关键顺序：先提交完整的 assistant 消息（含 tool_use），再执行工具并追加结果。
        // OpenAI 兼容接口要求 role=tool 紧跟在发起该调用的 assistant 消息之后。
        request.push_message(Message::assistant(response.content.clone()));

        if !response.has_tool_calls() {
            break;
        }

        for call in response.tool_calls() {
            println!("tool: {}({})", call.name(), call.input());
            let (output, is_error) = execute_tool(&workspace_root, call.name(), call.input());
            request.push_message(Message::tool_result(call.id(), output, is_error));
        }
    }

    Ok(())
}

async fn collect_streamed_response<P: Provider + ?Sized>(
    provider: &P,
    request: &Request,
    options: &CallOptions,
) -> ExampleResult<oven_llm::Response> {
    print!("\nassistant: ");
    io::stdout().flush()?;

    let response = complete_streaming(provider, request, options, |event| {
        if let Some(thinking) = event.thinking_delta() {
            print!("\x1b[90m{thinking}\x1b[0m");
        } else if let Some(text) = event.text_delta() {
            print!("{text}");
        } else {
            return;
        }
        let _ = io::stdout().flush();
    })
    .await?;
    println!();

    Ok(response)
}

fn coding_tools() -> Vec<Tool> {
    vec![
        Tool {
            name: "read_file".to_string(),
            description: Some("Read a UTF-8 text file from the coding workspace.".to_string()),
            input_schema: Arc::new(json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path from the workspace root" }
                },
                "required": ["path"],
                "additionalProperties": false
            })),
        },
        Tool {
            name: "write_file".to_string(),
            description: Some(
                "Create or replace a UTF-8 text file in the coding workspace.".to_string(),
            ),
            input_schema: Arc::new(json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Relative path from the workspace root" },
                    "content": { "type": "string", "description": "Complete replacement file content" }
                },
                "required": ["path", "content"],
                "additionalProperties": false
            })),
        },
    ]
}

fn execute_tool(workspace_root: &Path, name: &str, input: &Value) -> (String, bool) {
    match name {
        "read_file" => {
            let result = tool_path(workspace_root, input).and_then(|path| {
                let metadata = fs::metadata(&path).map_err(|error| error.to_string())?;
                if metadata.len() > MAX_FILE_BYTES {
                    return Err(format!(
                        "{} is {} bytes; only files up to {MAX_FILE_BYTES} bytes may be read",
                        oven_host::display_path(&path),
                        metadata.len()
                    ));
                }
                fs::read_to_string(&path).map_err(|error| error.to_string())
            });
            result_to_tool_output(result)
        }
        "write_file" => {
            let result = (|| {
                let path = tool_path(workspace_root, input)?;
                let content = input
                    .get("content")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "missing string field 'content'".to_string())?;
                if let Some(parent) = path.parent() {
                    fs::create_dir_all(parent).map_err(|error| error.to_string())?;
                }
                fs::write(&path, content).map_err(|error| error.to_string())?;
                Ok(format!(
                    "Wrote {} bytes to {}",
                    content.len(),
                    oven_host::display_path(&path)
                ))
            })();
            result_to_tool_output(result)
        }
        other => (format!("unknown tool: {other}"), true),
    }
}

fn result_to_tool_output(result: Result<String, String>) -> (String, bool) {
    match result {
        Ok(output) => (output, false),
        Err(error) => (error, true),
    }
}

/// 仅接受普通相对路径，避免工具通过 `..` 或绝对路径离开工作区。
fn tool_path(workspace_root: &Path, input: &Value) -> Result<PathBuf, String> {
    let relative_path = input
        .get("path")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing string field 'path'".to_string())?;
    let relative_path = Path::new(relative_path);

    if relative_path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(
            "path must be a non-empty relative path without '.' or '..' segments".to_string(),
        );
    }

    Ok(workspace_root.join(relative_path))
}

fn coding_workspace_root() -> ExampleResult<PathBuf> {
    let root = env::var_os("CODING_AGENT_ROOT")
        .map(PathBuf::from)
        .unwrap_or(env::current_dir()?);
    Ok(root.canonicalize()?)
}

fn coding_task() -> String {
    let task = env::args().skip(1).collect::<Vec<_>>().join(" ");
    if task.is_empty() {
        "Inspect this Rust project and suggest one small, useful improvement. Do not write files unless it is necessary to complete the improvement.".to_string()
    } else {
        task
    }
}
