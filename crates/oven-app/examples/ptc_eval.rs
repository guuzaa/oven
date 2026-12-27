//! Opt-in live comparison on synthetic and repository projects. Run with an empty HOME.
#[path = "ptc_eval/coding.rs"]
mod coding;
#[path = "ptc_eval/repo.rs"]
mod repo;
use oven_app::{
    AgentEvent, AgentMode, AppBuilder, AppEventKind, PTC_TOOL, ToolEvent, TurnEvent,
    config::AppConfig, init_plugin_processes,
};
use oven_llm::Usage;
use serde_json::{Value, json};
use std::{fs, time::Instant};

const REVIEW: &str = "Review the records in jobs. Return only the path and failure code for each JOB whose next line starts with FAIL. Ignore other failures. Do not change files.";
const SIZES: [usize; 4] = [3, 10, 30, 100];
const CASES: [(&str, &str); 4] = [
    ("review", REVIEW),
    (
        "edit",
        "In the jobs directory rename old_api() calls to new_api() in all .rs files. Preserve all other text and files. Do not run commands.",
    ),
    (
        "structure",
        "Trace the startup path from main.rs through its declared modules. Return just the final service name string used by start(). Do not edit files.",
    ),
    ("large", REVIEW),
];
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn main() -> Result<()> {
    init_plugin_processes();
    let repository = std::env::args().any(|a| matches!(a.as_str(), "--repo" | "--check-repo"));
    if (repository || std::env::args().any(|a| a == "--coding" || a == "--check-coding"))
        && let Some(ok) = coding::launch(repository)?
    {
        return if ok {
            Ok(())
        } else {
            Err("coding evaluation failed".into())
        };
    }
    if matches!(
        std::env::args().nth(1).as_deref(),
        Some("--check-coding" | "--check-repo")
    ) {
        return tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(coding::check_fixtures(repository));
    }
    let template = std::env::args().nth(1).as_deref() == Some("--first-template");
    if !template && std::env::args().nth(1).as_deref() != Some("--live") {
        return Err("pass --live to make paid DeepSeek requests".into());
    }
    if oven_app::dirs::config_home().is_none_or(|dir| dir.exists()) {
        return Err("set HOME to a fresh temporary directory".into());
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(compare(template))
}

async fn template_request(mut cfg: AppConfig) -> Result<()> {
    use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;
    cfg.active_provider_config_mut().unwrap().base_url = Some(server.uri());
    let dir = tempfile::tempdir()?;
    let app = AppBuilder::new(dir.path())
        .with_config(cfg)
        .await
        .open()
        .await?;
    app.set_mode(AgentMode::Ptc).await?;
    let answer = app.prompt("__FIRST_DECISION__").await;
    app.shutdown().await;
    let requests = server.received_requests().await.unwrap_or_default();
    let posts: Vec<_> = requests
        .iter()
        .filter(|r| r.method.as_str() == "POST")
        .collect();
    let [req] = posts.as_slice() else {
        return Err(format!(
            "expected one local request, saw {}: {:?}",
            posts.len(),
            answer.err()
        )
        .into());
    };
    let body: Value = req.body_json()?;
    let root = dir.path().canonicalize()?;
    println!(
        "{}",
        body.to_string()
            .replace(&*root.to_string_lossy(), "/workspace")
    );
    Ok(())
}

async fn compare(template: bool) -> Result<()> {
    let mut cfg = AppConfig {
        max_iters: 7,
        max_retries: 0,
        request_timeout_secs: 60,
        ..AppConfig::default()
    };
    let provider = cfg.active_provider_config_mut().unwrap();
    provider.apply_name_presets();
    provider.api_key = Some(if template {
        "local-template".into()
    } else {
        std::env::var("DEEPSEEK_API_KEY")?
    });
    provider.model = Some("deepseek-v4-flash".into());
    cfg.runtime.js = Some(r#"oven.setTools(["file_read","file_edit","grep","glob"])"#.into());
    cfg.subagents.enabled = false;
    if template {
        return template_request(cfg).await;
    }
    let args = std::env::args().skip(2).collect::<Vec<_>>();
    let extended = args.iter().any(|arg| arg == "--extended");
    let edits = args.iter().any(|arg| arg == "--edits");
    let repository = args.iter().any(|arg| arg == "--repo");
    let coding = repository || args.iter().any(|arg| arg == "--coding");
    if coding {
        if edits || (repository && args.iter().any(|a| a == "--coding")) {
            return Err("choose one of --edits, --coding or --repo".into());
        }
        coding::check_fixtures(repository).await?;
        cfg.runtime.js = Some(
            r#"oven.setTools(["file_read","file_edit","file_write","glob","grep","bash"])"#.into(),
        );
    }
    let ptc_only = args.iter().any(|arg| arg == "--ptc-only");
    if args.iter().any(|arg| {
        !matches!(
            arg.as_str(),
            "--extended" | "--ptc-only" | "--edits" | "--coding" | "--repo"
        )
    }) {
        return Err(
            "usage: ptc_eval --live [--extended] [--ptc-only] [--edits|--coding|--repo]".into(),
        );
    }
    let mut passed = true;
    for round in 0..if extended { 3 } else { 1 } {
        let cases = if repository {
            &repo::TASKS[..]
        } else if coding {
            &coding::TASKS[..]
        } else {
            &CASES[..]
        };
        for (index, &(case, prompt)) in cases.iter().enumerate() {
            let (case, prompt, size) = if coding {
                (case, prompt, 0)
            } else if edits {
                (CASES[1].0, CASES[1].1, SIZES[index])
            } else {
                (case, prompt, 3)
            };
            if !extended && case == "large" {
                continue;
            }
            let mut order = ["ptc", "agent"];
            if extended && (round + index) % 2 == 1 {
                order.reverse();
            }
            for variant in order {
                if ptc_only && variant == "agent" {
                    continue;
                }
                passed &= trial(&cfg, case, prompt, variant, round + 1, size).await?;
            }
        }
    }
    if !passed {
        return Err("evaluation failed, see individual JSON records".into());
    }
    Ok(())
}

fn fixture(large: bool, size: usize) -> Vec<(String, String)> {
    let mut files = Vec::new();
    for i in 0..if large { 24 } else { 12 } {
        let mut log = String::new();
        for j in 0..if large { 40 } else { 1 } {
            let status = match (large, i, j) {
                (false, 7, 0) => "FAIL E42",
                (true, 4, 13) => "FAIL E314",
                (true, 20, 31) => "FAIL E902",
                _ => "PASS",
            };
            log.push_str(&format!("JOB {}\n{status}\nFAIL unrelated\n", i + j * 24));
        }
        files.push((format!("jobs/{i}.log"), log));
    }
    for i in 0..size {
        files.push((format!("jobs/{i}.rs"), "fn work(){ old_api(); }\n".into()));
    }
    files.extend([
        (
            "main.rs".into(),
            "mod entry; fn main(){entry::start();}".into(),
        ),
        (
            "entry.rs".into(),
            "mod backend; pub fn start(){ backend::serve(backend::PRIMARY); }".into(),
        ),
        (
            "entry/backend.rs".into(),
            r#"pub const PRIMARY:&str="lark-971"; pub fn serve(_: &str) {}"#.into(),
        ),
    ]);
    files
}

fn correct(case: &str, answer: &str) -> bool {
    let expected: &[(&str, &str)] = match case {
        "review" => &[("jobs/7.log", "E42")],
        "large" => &[("jobs/4.log", "E314"), ("jobs/20.log", "E902")],
        "structure" => return answer.contains("lark-971"),
        "edit" => return true,
        _ => return false,
    };
    !answer.contains("unrelated")
        && answer.matches(".log").count() == expected.len()
        && expected.iter().all(|(path, code)| {
            answer
                .lines()
                .any(|line| line.contains(path) && line.contains(code))
        })
}

async fn trial(
    cfg: &AppConfig,
    case: &str,
    prompt: &str,
    variant: &str,
    round: usize,
    size: usize,
) -> Result<bool> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let coding = size == 0;
    let files = if coding {
        coding::files(case)?
    } else {
        fs::create_dir(root.join("jobs"))?;
        fs::create_dir(root.join("entry"))?;
        fixture(case == "large", size)
    };
    let prompt = if coding {
        coding::prompt(prompt)
    } else {
        prompt.to_owned()
    };
    for (path, body) in &files {
        fs::write(root.join(path), body)?;
    }
    let app = AppBuilder::new(root)
        .with_config(cfg.clone())
        .await
        .open()
        .await?;
    let mode = if variant == "agent" {
        AgentMode::Agent
    } else {
        AgentMode::Ptc
    };
    app.set_mode(mode).await?;
    let mut rx = app.subscribe();
    let start = Instant::now();
    let answer = app.prompt(&prompt).await;
    let elapsed = start.elapsed();
    let mut total = Usage::default();
    let mut steps = 0;
    let mut tools = Vec::new();
    let mut errors = 0;
    let mut provider_ms = 0u64;
    let mut programs = Vec::new();
    while let Ok(event) = rx.try_recv() {
        let AppEventKind::Agent(env) = &event.kind else {
            continue;
        };
        match &env.event {
            AgentEvent::Usage { usage, .. } => total += *usage,
            AgentEvent::Turn(TurnEvent::StepFinished {
                provider_ms: ms, ..
            }) => {
                steps += 1;
                provider_ms += ms;
            }
            AgentEvent::Tool(ToolEvent::Started { name, view, .. }) if name == PTC_TOOL => {
                programs.push(view.detail.clone());
            }
            AgentEvent::Tool(ToolEvent::Finished {
                name,
                result,
                duration_ms,
                ..
            }) => {
                let execution = if name == PTC_TOOL && result.is_success() {
                    serde_json::from_str::<Value>(result.output())?
                        .get("execution")
                        .cloned()
                } else if name == "bash" && result.is_success() {
                    Some(
                        json!({"tests_passed":result.output().contains("Ran ") && result.output().trim_end().ends_with("OK")}),
                    )
                } else {
                    None
                };
                errors += usize::from(!result.is_success());
                tools.push(json!({"name":name, "ms":duration_ms, "step":steps+1,
                    "error":(!result.is_success()).then(||result.output()),"execution":execution}));
            }
            _ => {}
        }
    }
    let modified = (0..size)
        .filter(|i| {
            fs::read_to_string(root.join(format!("jobs/{i}.rs")))
                .is_ok_and(|s| s == "fn work(){ new_api(); }\n")
        })
        .count();
    let checks = if coding {
        Some(coding::verify(root, case, &files).await?)
    } else {
        None
    };
    let tested = coding && coding::tested_after_edits(&tools);
    let ok = answer.as_ref().is_ok_and(|a| coding || correct(case, a))
        && (mode != AgentMode::Ptc
            || (!programs.is_empty() && tools.iter().all(|t| t["name"] == PTC_TOOL)))
        && if coding {
            checks == Some((true, true)) && tested
        } else {
            files.iter().all(|(path, text)| {
                let expected =
                    if case == "edit" && path.starts_with("jobs/") && path.ends_with(".rs") {
                        text.replace("old_api", "new_api")
                    } else {
                        text.clone()
                    };
                fs::read_to_string(root.join(path)).is_ok_and(|s| s == expected)
            })
        };
    let modified = if coding {
        files
            .iter()
            .filter(|(p, text)| fs::read_to_string(root.join(p)).is_ok_and(|s| s != *text))
            .count()
            + usize::from(root.join("labels.py").is_file())
    } else {
        modified
    };
    println!(
        "{}",
        json!({
            "public":checks.map(|v|v.0),"hidden":checks.map(|v|v.1),"tested":tested,
            "case":case,"files":if coding {files.len()}else{size},"modified":modified,"mode":variant,"model":app.state().levels.model,"round":round,
            "ok":ok,"elapsed_ms":elapsed.as_millis(),"steps":steps,"provider_ms":provider_ms,
            "errors":errors,"usage":total,"tools":tools,"programs":programs,
            "answer":answer.as_ref().ok(),"failure":answer.as_ref().err().map(ToString::to_string),
        })
    );
    app.shutdown().await;
    Ok(ok)
}
