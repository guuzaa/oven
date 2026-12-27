use std::fmt::Write;
use std::path::Path;

use super::instructions::InstructionDoc;

const BASE_PROMPT: &str = include_str!("../../../../../runtime/prompts/system_prompt.md");
pub const MEMORY_PROMPT: &str = include_str!("../../../../../runtime/prompts/memory.md");

/// Swap only the bundled prefix. Project instructions, skills and custom
/// prompts are user content and must survive a mode switch byte-for-byte.
pub(crate) fn ptc_system(system: &str) -> String {
    let base = system
        .strip_prefix(super::TOP_LEVEL_PROMPT.trim())
        .and_then(|s| s.strip_prefix("\n\n"))
        .unwrap_or(system);
    let Some(suffix) = base.strip_prefix(BASE_PROMPT.trim()) else {
        return system.to_owned();
    };
    let Some((_, safety)) = BASE_PROMPT.trim().split_once("# Safety") else {
        return system.to_owned();
    };
    let intro = include_str!("../../../../../runtime/prompts/ptc_base.md").trim();
    format!("{intro}\n\n# Safety{safety}{suffix}")
}

/// Section identifiers stay in the host. Preserve the original prompt bytes.
pub(crate) fn append_section(out: &mut String, id: &str, body: std::fmt::Arguments<'_>) {
    tracing::trace!(section = id, "system prompt section");
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.write_fmt(body).expect("writing to a string");
}

pub fn system_prompt(
    root: &Path,
    instructions: &[InstructionDoc],
    skills: Option<String>,
) -> String {
    compose_prompt(root, instructions, skills, BASE_PROMPT, true)
}

pub fn compose_prompt(
    root: &Path,
    instructions: &[InstructionDoc],
    skills: Option<String>,
    base: &str,
    context: bool,
) -> String {
    if !context {
        return base.trim().to_owned();
    }
    let mut out = base.trim().to_owned();
    append_section(&mut out, "environment", format_args!("{}", env_block(root)));
    static_prompt(instructions, skills, &out, context)
}

pub fn static_prompt(
    instructions: &[InstructionDoc],
    skills: Option<String>,
    base: &str,
    context: bool,
) -> String {
    let mut out = base.trim().to_owned();
    if !context {
        return out;
    }
    for doc in instructions {
        let id = match doc.scope {
            super::InstructionScope::Global => "instructions.global",
            super::InstructionScope::Project => "instructions.project",
        };
        append_section(
            &mut out,
            id,
            format_args!(
                "## {} Instructions (from {})\n\n{}\n\n",
                doc.scope,
                oven_host::display_path(&doc.path),
                doc.content
            ),
        );
    }
    if let Some(extra) = skills {
        append_section(
            &mut out,
            "skills",
            format_args!("## Available Skills\n\n{extra}"),
        );
    }
    out
}

pub(crate) fn env_block(root: &Path) -> String {
    let workspace = canonical_root(root);
    let git = if is_git_repo(root) { "yes" } else { "no" };
    format!(
        "<env>\n  Workspace root folder: {workspace}\n  Is directory a git repo: {git}\n  Platform: {}\n  Today's date: {}\n</env>",
        platform(),
        today(),
    )
}

fn canonical_root(root: &Path) -> String {
    oven_host::display_path(root.canonicalize().as_deref().unwrap_or(root))
}

#[inline]
fn platform() -> &'static str {
    std::env::consts::OS
}

#[inline]
fn is_git_repo(start: &Path) -> bool {
    let start = start.canonicalize().unwrap_or_else(|_| start.to_path_buf());
    start.ancestors().any(|dir| dir.join(".git").exists())
}

#[inline]
fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d %:z").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::core::prompt_template::instructions::{InstructionScope, load_instructions};

    #[test]
    fn ptc_replaces_only_bundled_tool_guidance() {
        let suffix = "\n\n## Project Instructions\nKeep file_edit examples unchanged.\n\n## Available Skills\n- test";
        let system = format!(
            "{}\n\n{}{suffix}",
            super::super::TOP_LEVEL_PROMPT.trim(),
            BASE_PROMPT.trim()
        );
        let ptc = ptc_system(&system);
        assert!(ptc.ends_with(suffix));
        assert!(ptc.contains(BASE_PROMPT.trim().split_once("# Safety").unwrap().1));
        assert!(!ptc.contains("Prefer `file_edit`"));
        assert!(!ptc.contains("delegate broad"));
        let custom = format!("User policy\n{system}");
        assert_eq!(ptc_system(&custom), custom);
    }

    #[test]
    fn system_prompt_includes_bundled_markdown() {
        let prompt = system_prompt(Path::new("."), &[], None);
        assert!(prompt.starts_with(BASE_PROMPT.trim()));
    }

    #[test]
    fn shared_prompt_leaves_top_level_tools_to_the_caller() {
        for tool in ["`answer`", "`todo_write`", "`task`"] {
            assert!(!BASE_PROMPT.contains(tool), "{tool}");
        }
    }

    #[tokio::test]
    async fn system_prompt_includes_instruction_docs() {
        let tmp = tempdir::TempDir::new("app-instructions").unwrap();
        let root = tmp.path().join("ws");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("CLAUDE.md"), "project rules\n").unwrap();

        let docs = load_instructions(None, &root).await;
        let prompt = system_prompt(&root, &docs, None);
        assert!(prompt.contains("## Project Instructions"));
        assert!(prompt.contains("project rules"));
        assert!(prompt.contains("<env>"));
        assert!(prompt.find("</env>").unwrap() < prompt.find("## Project Instructions").unwrap());
    }

    #[test]
    fn system_prompt_labels_user_and_project_docs() {
        let docs = vec![
            InstructionDoc {
                scope: InstructionScope::Global,
                path: PathBuf::from("/cfg/AGENTS.md"),
                content: "global rules\n".into(),
            },
            InstructionDoc {
                scope: InstructionScope::Project,
                path: PathBuf::from("/ws/CLAUDE.md"),
                content: "project rules\n".into(),
            },
        ];
        let prompt = system_prompt(Path::new("."), &docs, None);
        assert!(prompt.contains("## Global Instructions (from /cfg/AGENTS.md)"));
        assert!(prompt.contains("## Project Instructions (from /ws/CLAUDE.md)"));
        assert!(prompt.find("global rules").unwrap() < prompt.find("project rules").unwrap());
    }

    #[test]
    fn system_prompt_appends_skills() {
        let prompt = system_prompt(Path::new("."), &[], Some("- **files**: read files".into()));
        assert!(prompt.contains("## Available Skills"));
        assert!(prompt.contains("- **files**: read files"));
    }

    #[test]
    fn env_block_lists_workspace_and_git() {
        let tmp = tempdir::TempDir::new("env-git").unwrap();
        let root = tmp.path().join("ws");
        std::fs::create_dir_all(root.join(".git")).unwrap();

        let block = env_block(&root);
        let workspace = canonical_root(&root);
        assert!(block.starts_with("<env>\n"));
        assert!(!block.contains(r"\\?\"));
        assert!(block.contains(&format!("  Workspace root folder: {workspace}")));
        assert!(block.contains("  Is directory a git repo: yes"));
        assert!(block.contains(&format!("  Platform: {}", platform())));
        assert!(block.contains(&format!("  Today's date: {}", today())));
        assert!(!block.contains("Working directory"));
        assert!(block.ends_with("</env>"));
    }

    #[test]
    fn env_block_detects_a_git_repo_in_a_parent() {
        let tmp = tempdir::TempDir::new("env-parent-git").unwrap();
        std::fs::create_dir_all(tmp.path().join(".git")).unwrap();
        let nested = tmp.path().join("nested");
        std::fs::create_dir_all(&nested).unwrap();

        let block = env_block(&nested);
        assert!(block.contains("  Is directory a git repo: yes"));
    }

    #[test]
    fn env_block_reports_non_git() {
        let tmp = tempdir::TempDir::new("env-nogit").unwrap();
        let block = env_block(tmp.path());
        assert!(block.contains("  Is directory a git repo: no"));
    }
}
