//! Skills: named guidance modules that contribute system context to the
//! agent.
//!
//! Each skill is a directory containing a `SKILL.md` file with a
//! `description:` YAML frontmatter. Only the description is injected into
//! the system prompt (as `- **<id>**: <description>` lines); the full document
//! body is never loaded up front. The `skill_read` tool reads it from the
//! paths reported by [`SkillRegistry::sources`].
//!
//! Discovery is directory-driven: [`SkillRegistry::load_from_dirs`] scans
//! each directory's immediate subdirectories. The app decides which
//! directories to search (user data dir, project `.oven/skills`, ...) and
//! later dirs override earlier skills with the same id.
//!
//! A skill is deliberately *not* a tool bundle: it only contributes
//! guidance. Tools are a separate concern, mounted independently.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::string::String;

use futures::{StreamExt, stream};
use oven_host::split_frontmatter;

/// Canonical filename of the guidance document inside a skill directory.
pub const SKILL_FILE: &str = "SKILL.md";

/// A guidance module. Skills are discovered once at startup and their
/// descriptions are merged into the agent's system prompt.
pub trait Skill: Send + Sync {
    /// Stable identifier, e.g. `"files"`. Matches the skill directory name.
    fn id(&self) -> &str;
    /// Short description injected into the system prompt.
    fn description(&self) -> &str;
    /// Source document on disk. When present, the skill body can be read on
    /// demand; otherwise the skill has no body.
    fn source(&self) -> Option<&Path> {
        None
    }
}

/// Collects discovered skills and exposes their merged prompt contribution
/// in one place.
#[derive(Default)]
pub struct SkillRegistry {
    skills: BTreeMap<String, Box<dyn Skill>>,
}

impl SkillRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, skill: Box<dyn Skill>) {
        let id = skill.id().to_string();
        self.skills.insert(id, skill);
    }

    pub fn contains(&self, id: &str) -> bool {
        self.skills.contains_key(id)
    }

    pub fn ids(&self) -> Vec<&str> {
        self.skills.keys().map(String::as_str).collect()
    }

    /// (id, source path) pairs for skills backed by a document on disk.
    pub fn sources(&self) -> Vec<(String, PathBuf)> {
        self.skills
            .iter()
            .filter_map(|(id, s)| s.source().map(|p| (id.clone(), p.to_path_buf())))
            .collect()
    }

    /// System prompt contribution: one `- **<id>**: <description>` line per
    /// skill. The order is lexicographic (deterministic across runs).
    pub fn merged_system_prompt(&self) -> Option<String> {
        let mut parts = Vec::with_capacity(self.skills.len());
        for (id, skill) in &self.skills {
            parts.push(format!("- **{id}**: {}", skill.description()));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n"))
        }
    }

    /// Discover skills from the given directories. For each immediate
    /// subdirectory containing a `SKILL.md` file with a `description:`
    /// frontmatter, the directory name becomes the skill id. Later
    /// directories override earlier ones; missing or unreadable entries are
    /// skipped.
    pub async fn load_from_dirs(&mut self, dirs: &[PathBuf]) {
        if dirs.is_empty() {
            return;
        }
        // Batch filesystem work instead of dispatching each stat and read
        // separately. Preserve directory precedence even when later batches
        // finish first, and bound the number of simultaneous file reads.
        let dirs = dirs.to_vec();
        let paths = tokio::task::spawn_blocking(move || {
            let mut paths = Vec::new();
            for dir in dirs {
                if let Ok(entries) = std::fs::read_dir(dir) {
                    paths.extend(entries.flatten().map(|entry| entry.path()));
                }
            }
            paths
        })
        .await
        .expect("skill directory scan failed");
        let mut batches = stream::iter(paths)
            .chunks(32)
            .map(|batch| {
                tokio::task::spawn_blocking(move || {
                    batch.into_iter().filter_map(read_skill).collect::<Vec<_>>()
                })
            })
            .buffered(4);
        while let Some(result) = batches.next().await {
            for skill in result.expect("skill scan worker failed") {
                self.register(Box::new(skill));
            }
        }
    }
}

fn read_skill(dir: PathBuf) -> Option<FileSkill> {
    let path = dir.join(SKILL_FILE);
    if !path.is_file() {
        return None;
    }
    let raw = std::fs::read_to_string(&path).ok()?;
    Some(FileSkill {
        id: dir.file_name()?.to_str()?.to_string(),
        description: parse_description(&raw)?,
        path,
    })
}

struct FileSkill {
    id: String,
    description: String,
    path: PathBuf,
}

impl Skill for FileSkill {
    fn id(&self) -> &str {
        &self.id
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn source(&self) -> Option<&Path> {
        Some(&self.path)
    }
}

pub(crate) fn parse_description(raw: &str) -> Option<String> {
    let (front, _) = split_frontmatter(raw)?;
    let meta: serde_yaml::Value = serde_yaml::from_str(front).ok()?;
    let desc = meta.get("description")?.as_str()?.trim().to_string();
    if desc.is_empty() { None } else { Some(desc) }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct HelperSkill;
    impl Skill for HelperSkill {
        fn id(&self) -> &str {
            "helper"
        }
        fn description(&self) -> &str {
            "be helpful"
        }
    }

    #[test]
    fn merged_system_prompt_uses_id_and_description() {
        let mut reg = SkillRegistry::new();
        reg.register(Box::new(HelperSkill));
        assert_eq!(reg.ids(), ["helper"]);
        assert!(reg.sources().is_empty());
        let p = reg.merged_system_prompt().unwrap();
        assert!(p.contains("- **helper**: be helpful"));
    }

    #[test]
    fn empty_registry_contributes_nothing() {
        assert!(SkillRegistry::new().merged_system_prompt().is_none());
    }

    #[tokio::test]
    async fn loads_skills_from_directories() {
        let tmp = tempdir::TempDir::new("skill-fs").unwrap();
        let dir = tmp.path();
        std::fs::create_dir_all(dir.join("files")).unwrap();
        std::fs::write(
            dir.join("files").join(SKILL_FILE),
            "---\ndescription: read files carefully\n---\nfull guidance\n",
        )
        .unwrap();

        let mut reg = SkillRegistry::new();
        reg.load_from_dirs(&[dir.to_path_buf()]).await;
        assert!(reg.contains("files"));
        let p = reg.merged_system_prompt().unwrap();
        assert!(p.contains("- **files**: read files carefully"));
        assert!(!p.contains("full guidance"));
    }

    #[tokio::test]
    async fn later_dirs_override_same_skill_id() {
        let tmp = tempdir::TempDir::new("skill-override").unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        // Place the overrides in separate batches. Completion order must not
        // affect precedence, or discard previously registered skills.
        for i in 0..64 {
            let dir = a.join(format!("skill-{i}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join(SKILL_FILE), "---\ndescription: test\n---\n").unwrap();
        }
        for dir in [&a, &b] {
            std::fs::create_dir_all(dir.join("s")).unwrap();
        }
        std::fs::write(
            a.join("s").join(SKILL_FILE),
            "---\ndescription: first\n---\nbody a\n",
        )
        .unwrap();
        std::fs::write(
            b.join("s").join(SKILL_FILE),
            "---\ndescription: second\n---\nbody b\n",
        )
        .unwrap();

        let mut reg = SkillRegistry::new();
        reg.register(Box::new(HelperSkill));
        reg.load_from_dirs(&[a, b.clone()]).await;
        assert_eq!(reg.ids().len(), 66);
        assert!(reg.contains("helper"));
        assert_eq!(
            reg.skills["s"].source(),
            Some(b.join("s").join(SKILL_FILE).as_path())
        );
        let p = reg.merged_system_prompt().unwrap();
        assert!(p.contains("second"));
        assert!(!p.contains("first"));
    }

    #[test]
    fn description_containing_dashes_is_kept_whole() {
        assert_eq!(
            parse_description("---\ndescription: HTTP/2 only --- no fallback\n---\nbody\n")
                .as_deref(),
            Some("HTTP/2 only --- no fallback")
        );
    }

    #[tokio::test]
    async fn skills_without_description_are_skipped() {
        let tmp = tempdir::TempDir::new("skill-nodesc").unwrap();
        std::fs::create_dir_all(tmp.path().join("x")).unwrap();
        std::fs::write(tmp.path().join("x").join(SKILL_FILE), "no frontmatter here").unwrap();

        let mut reg = SkillRegistry::new();
        reg.load_from_dirs(&[tmp.path().to_path_buf()]).await;
        assert!(!reg.contains("x"));
    }
}
