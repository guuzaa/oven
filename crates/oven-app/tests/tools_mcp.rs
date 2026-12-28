//! Config-driven tool and MCP registration through the app layer.

use std::io::Write;
use std::path::Path;

use oven_app::config::AppConfig;
use oven_app::{AppBuilder, McpServerConfig};

#[tokio::test]
async fn project_cannot_enable_tools_or_mcps() {
    let tmp = tempdir::TempDir::new("app-apply").unwrap();
    let root = tmp.path().join("ws");
    std::fs::create_dir_all(&root).unwrap();
    let cfg_path = root.join(".oven.toml");
    write(
        &cfg_path,
        r#"
tools = ["file_read", "file_write", "bash"]

[mcps.filesystem]
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]
"#,
    );
    let cfg = AppConfig::load(None, Some(&cfg_path)).await.unwrap();
    assert!(cfg.tools.is_empty());
    assert!(cfg.mcps.is_empty());

    let app = AppBuilder::new(&root).with_config(cfg).await;
    let tools = app.tools().merged_tools();
    let names: Vec<&str> = tools.iter().map(|t| t.name()).collect();
    assert!(names.contains(&"file_read"));
    assert!(names.contains(&"file_write"));
    assert!(names.contains(&"bash"));

    assert!(app.mcps().is_empty());
}

#[tokio::test]
async fn unknown_tool_is_skipped_silently() {
    let cfg: AppConfig = toml::from_str(r#"tools = ["file_read", "nope-tool"]"#).unwrap();
    let tmp = tempdir::TempDir::new("app-unknown-ids").unwrap();
    let app = AppBuilder::new(tmp.path()).with_config(cfg).await;
    assert!(app.tools().contains("file_read"));
    assert!(!app.tools().contains("nope-tool"));
}

#[tokio::test]
async fn filesystem_skills_are_not_implicitly_loaded() {
    let tmp = tempdir::TempDir::new("app-skill-fs").unwrap();
    let root = tmp.path();
    let dir = root.join(".oven/skills/test");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        "---\ndescription: be precise\n---\nfull guidance body\n",
    )
    .unwrap();

    let app = AppBuilder::new(root)
        .with_config(AppConfig::default())
        .await;
    assert!(!app.skills().contains("test"));
    assert!(app.skills().merged_system_prompt().is_none());
}

#[test]
fn register_skill_contributes_description() {
    use oven_app::Skill;

    struct TestSkill;
    impl Skill for TestSkill {
        fn id(&self) -> &str {
            "test"
        }
        fn description(&self) -> &str {
            "use the tools carefully"
        }
    }

    let tmp = tempdir::TempDir::new("app-skill-register").unwrap();
    let mut app = AppBuilder::new(tmp.path());
    app.register_skill(Box::new(TestSkill));
    assert!(app.skills().contains("test"));
    let prompt = app.skills().merged_system_prompt().unwrap();
    assert!(prompt.contains("- **test**: use the tools carefully"));
    assert!(prompt.contains("use the tools carefully"));
}

#[tokio::test]
async fn empty_command_mcp_is_dropped() {
    let cfg_toml = r#"
[mcps.bad]
command = ""
"#;
    let cfg: AppConfig = toml::from_str(cfg_toml).unwrap();
    let tmp = tempdir::TempDir::new("app-bad-mcp").unwrap();
    let app = AppBuilder::new(tmp.path()).with_config(cfg).await;
    assert!(app.mcps().is_empty());
}

#[test]
fn default_tools_when_none_requested() {
    let tmp = tempdir::TempDir::new("app-fallback").unwrap();
    let app = AppBuilder::new(tmp.path());
    // Tools default independently of skills: an unconfigured App still mounts
    // the built-in set.
    let names = app.tools().names();
    assert!(names.contains(&"file_read"));
    assert!(names.contains(&"file_write"));
    assert!(names.contains(&"bash"));
}

fn write(path: &Path, content: &str) {
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(content.as_bytes()).unwrap();
}

#[test]
fn _mcp_server_config_roundtrip() {
    let cfg = McpServerConfig {
        command: "nvim".into(),
        args: vec!["-d".into()],
        env: [("X".to_string(), "Y".to_string())].into(),
        ..Default::default()
    };
    let s = toml::to_string(&cfg).unwrap();
    let back: McpServerConfig = toml::from_str(&s).unwrap();
    assert_eq!(cfg, back);
}
