use super::*;
use oven_llm::{Message, Role};

impl Session {
    /// Copy the prefix before a user prompt, or through the selected assistant
    /// text. A partial assistant step must never retain unanswered tool calls.
    /// An empty prefix opens as an unsaved draft.
    pub async fn branch(
        &self,
        root: &Path,
        index: usize,
        answer: Option<String>,
    ) -> Result<Option<String>, SessionError> {
        self.branch_with_title(root, index, answer, None).await
    }

    /// Persist the branch title together with its initial history.
    pub async fn branch_with_title(
        &self,
        root: &Path,
        index: usize,
        answer: Option<String>,
        title: Option<String>,
    ) -> Result<Option<String>, SessionError> {
        let mut records = self.load_records().await?;
        Self::retain_prefix(&mut records, index, answer)?;
        if !records
            .iter()
            .any(|r| matches!(r, Record::Message { message, .. } if message.role == Role::User))
        {
            return Ok(None);
        }
        let archive = session_meta(&records).and_then(|m| m.archive.clone());
        records.retain(|r| !matches!(r, Record::SessionMeta(_)));
        let root = canonical_root(root);
        records.insert(
            0,
            Record::SessionMeta(SessionMeta {
                archive,
                title,
                working_dir: Some(root.clone()),
                root,
                format_version: SESSION_FORMAT_VERSION,
                created_at: std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64,
            }),
        );
        let dir = self.path.parent().unwrap();
        let branch = Session::resolve(dir, None).await?.lock_writer().await?;
        let result = async {
            self.copy_history_assets(&branch, &records).await?;
            branch.write_branch(&records).await
        }
        .await;
        if let Err(e) = result {
            let _ = fs::remove_file(branch.path()).await;
            let _ = fs::remove_dir_all(branch.path.with_extension("assets")).await;
            return Err(e);
        }
        Ok(Some(branch.id))
    }

    pub(crate) async fn copy_history_assets(
        &self,
        target: &Session,
        records: &[Record],
    ) -> Result<(), SessionError> {
        if let Some(archive) = session_meta(records).and_then(|m| m.archive.as_ref()) {
            self.branch_archive(target, archive.segments).await?;
        }
        let ids: Vec<_> = records
            .iter()
            .filter_map(|record| match record {
                Record::TurnChanges(summary) if summary.files > 0 => Some(summary.id.clone()),
                _ => None,
            })
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let src = self.path.with_extension("assets");
        let dst = target.path.with_extension("assets");
        tokio::task::spawn_blocking(move || {
            for id in ids {
                if let Err(error) = super::changes::copy(&src, &dst, &id) {
                    tracing::warn!(%error, %id, "could not copy turn details");
                }
            }
        })
        .await
        .map_err(|e| SessionError::Io(self.path.clone(), std::io::Error::other(e)))?;
        Ok(())
    }

    pub(crate) fn retain_prefix(
        records: &mut Vec<Record>,
        index: usize,
        answer: Option<String>,
    ) -> Result<(), SessionError> {
        if index == 0 && session_meta(records).is_some_and(|m| m.archive.is_some()) {
            return Err(SessionError::InvalidBranch);
        }
        let mut positions = records
            .iter()
            .enumerate()
            .filter_map(|(i, r)| matches!(r, Record::Message { .. }).then_some(i));
        let Some(at) = positions.nth(index) else {
            return Err(SessionError::InvalidBranch);
        };
        let end = positions.next().unwrap_or(records.len());
        let Record::Message { message, .. } = &mut records[at] else {
            unreachable!()
        };
        let cut = match (message.role, answer) {
            (Role::User, None) => at,
            (Role::Assistant, Some(text)) if !text.trim().is_empty() => {
                if message.text() != text
                    || message
                        .content
                        .iter()
                        .any(|block| matches!(block, oven_llm::ContentBlock::ToolUse(_)))
                {
                    *message = Message::assistant_text(text);
                }
                end
            }
            _ => return Err(SessionError::InvalidBranch),
        };
        // Only messages count toward a span, not usage or thinking records.
        let mut removed = 0;
        let mut prefix = None;
        for record in &records[cut..] {
            match record {
                Record::Message { .. } => removed += 1,
                Record::TurnChanges(changes) => {
                    prefix = changes.retained_prefix(removed);
                    break;
                }
                _ => {}
            }
        }
        records.truncate(cut);
        if let Some(prefix) = prefix {
            records.push(Record::TurnChanges(prefix));
        }
        Ok(())
    }

    async fn write_branch(&self, records: &[Record]) -> Result<(), SessionError> {
        for record in records {
            let Record::Message { message, .. } = record else {
                continue;
            };
            let mut images: Vec<_> = message.image_refs().cloned().collect();
            if images.is_empty() {
                continue;
            }
            let path = self.path.clone();
            tokio::task::spawn_blocking(move || crate::images::save(&path, &mut images))
                .await
                .map_err(|e| SessionError::Io(self.path.clone(), std::io::Error::other(e)))??;
        }
        self.overwrite(records).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_llm::{ContentBlock, ImageSource};

    fn message(timestamp: u64, message: Message) -> Record {
        Record::Message {
            timestamp,
            message,
            model: None,
        }
    }

    #[test]
    fn branches_inside_a_measured_execution_keep_its_span_without_the_manifest() {
        let records = vec![
            message(1, Message::user_text("edit")),
            message(2, Message::assistant_text("working")),
            Record::Thinking {
                timestamp: 2,
                duration_ms: 10,
            },
            message(3, Message::user_text("also check")),
            message(4, Message::assistant_text("done")),
            Record::Thinking {
                timestamp: 4,
                duration_ms: 20,
            },
            Record::TurnChanges(std::sync::Arc::new(oven_proto::TurnChanges {
                id: "full".into(),
                message_count: 4,
                files: 1,
                ..Default::default()
            })),
            message(5, Message::user_text("next turn")),
        ];
        for (index, answer) in [(1, Some("working".into())), (2, None), (4, None)] {
            let mut branch = records.clone();
            Session::retain_prefix(&mut branch, index, answer).unwrap();
            let Record::TurnChanges(summary) = branch.last().unwrap() else {
                panic!("missing execution boundary");
            };
            if index == 4 {
                assert_eq!(summary.id, "full");
                assert!(!summary.truncated);
            } else {
                assert!(summary.truncated);
                assert_eq!(summary.message_count, 2);
                assert!(summary.id.is_empty());
                assert_eq!(summary.files, 0);
            }
        }
        let mut empty = records;
        Session::retain_prefix(&mut empty, 0, None).unwrap();
        assert!(empty.is_empty());
    }

    #[tokio::test]
    async fn missing_asset_aborts_branch_without_losing_the_image_only_preview() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let session = Session::open(dir, "photos").await.unwrap();
        let image = crate::images::from_rgba(1, 1, vec![255; 4]).unwrap();
        let root = canonical_root(dir);
        session
            .overwrite(&[
                Record::SessionMeta(SessionMeta {
                    archive: None,
                    title: None,
                    root: root.clone(),
                    working_dir: Some(root.clone()),
                    created_at: 1,
                    format_version: SESSION_FORMAT_VERSION,
                }),
                message(
                    1,
                    Message::user(vec![ContentBlock::Image {
                        source: ImageSource::Asset(image),
                    }]),
                ),
                message(2, Message::assistant_text("done")),
            ])
            .await
            .unwrap();
        assert!(matches!(
            session.branch(dir, 1, Some("done".into())).await,
            Err(SessionError::Attachment(report)) if report.code()==oven_errors::Code::AttachmentMissing
        ));
        let entries = summaries(dir, &[root.into()]).await.unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].first_user_text, "[Image]");
        assert_eq!(entries[0].id, "photos");
    }

    #[tokio::test]
    async fn branching_at_unchanged_text_removes_unanswered_tools() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let source = Session::open(root, "source").await.unwrap();
        let reply = Message::assistant(vec![
            ContentBlock::text("checking"),
            ContentBlock::ToolUse(oven_llm::ToolUse::new(
                "pending",
                "read",
                serde_json::json!({}),
            )),
        ]);
        source
            .overwrite(&[message(1, Message::user_text("go")), message(2, reply)])
            .await
            .unwrap();
        let id = source
            .branch(root, 1, Some("checking".into()))
            .await
            .unwrap()
            .unwrap();
        let branch = Session::open(root, &id).await.unwrap();
        let records = branch.load_records().await.unwrap();
        assert!(matches!(records.last(), Some(Record::Message {message, ..})
            if message.role == Role::Assistant && message.text() == "checking" && message.content.len() == 1));
    }

    #[tokio::test]
    async fn prefixes_survive_source_deletion_with_images_and_only_earlier_usage() {
        let tmp = tempdir::TempDir::new("branch").unwrap();
        let dir = tmp.path();
        let source = Session::open(dir, "source").await.unwrap();
        let mut image = crate::images::from_rgba(1, 1, vec![1, 2, 3, 255]).unwrap();
        crate::images::save(source.path(), std::slice::from_mut(&mut image)).unwrap();
        let bytes = image.read().unwrap();
        let draft = crate::images::detach(&image).unwrap();
        source
            .overwrite(&[
                message(
                    10,
                    Message::user(vec![
                        ContentBlock::text("first"),
                        ContentBlock::Image {
                            source: ImageSource::Asset(image),
                        },
                    ]),
                ),
                message(11, Message::assistant_text("original")),
                Record::TokenUsage {
                    timestamp: 11,
                    usage: Usage::default(),
                    breakdown: None,
                },
                message(12, Message::user_text("second")),
                message(13, Message::assistant_text("later")),
                Record::TokenUsage {
                    timestamp: 13,
                    usage: Usage::default(),
                    breakdown: None,
                },
            ])
            .await
            .unwrap();
        let original = fs::read(source.path()).await.unwrap();
        assert_eq!(source.branch(dir, 0, None).await.unwrap(), None);
        assert!(matches!(
            source.branch(dir, 99, None).await,
            Err(SessionError::InvalidBranch)
        ));
        let prompt = source.branch(dir, 2, None).await.unwrap().unwrap();
        let answer = source
            .branch(dir, 1, Some("edit".into()))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(prompt, answer);
        assert_eq!(fs::read(source.path()).await.unwrap(), original);
        delete(dir, "source").await.unwrap();
        assert_eq!(draft.read().unwrap(), bytes);
        for (id, text) in [(&prompt, "original"), (&answer, "edit")] {
            let branch = Session::open(dir, id).await.unwrap();
            let saved = branch.load_records().await.unwrap();
            let [
                Record::SessionMeta(_),
                Record::Message { message: user, .. },
                Record::Message { message: reply, .. },
                Record::TokenUsage { timestamp: 11, .. },
            ] = saved.as_slice()
            else {
                panic!("{saved:?}")
            };
            assert_eq!(reply.text(), text);
            assert_eq!(user.image_refs().next().unwrap().read().unwrap(), bytes);
        }
        assert_eq!(delete_project(dir, dir).await.unwrap().len(), 2);
        for id in [prompt, answer] {
            assert!(!dir.join(format!("{id}.assets")).exists());
            assert!(!dir.join(format!("{id}.jsonl")).exists());
        }
    }

    #[tokio::test]
    async fn project_delete_preflights_writers_and_preserves_other_projects() {
        let tmp = tempdir::TempDir::new("projects").unwrap();
        let dir = tmp.path();
        let project = dir.join("project");
        fs::create_dir(&project).await.unwrap();
        let file = project.join("work.txt");
        fs::write(&file, "keep").await.unwrap();
        for (id, root) in [
            ("one", project.as_path()),
            ("two", &project),
            ("other", dir),
        ] {
            let session = Session::open(dir, id).await.unwrap();
            let root = canonical_root(root);
            session
                .overwrite(&[
                    Record::SessionMeta(SessionMeta {
                        archive: None,
                        title: None,
                        working_dir: Some(root.clone()),
                        root,
                        created_at: 1,
                        format_version: SESSION_FORMAT_VERSION,
                    }),
                    message(1, Message::user_text(id)),
                ])
                .await
                .unwrap();
        }
        record_recent(dir, &project, "one").await.unwrap();
        record_recent(dir, dir, "other").await.unwrap();
        let busy = Session::open(dir, "two")
            .await
            .unwrap()
            .lock_writer()
            .await
            .unwrap();
        assert!(matches!(
            delete_project(dir, &project).await,
            Err(SessionError::Busy(_))
        ));
        assert!(dir.join("one.jsonl").exists());
        drop(busy);
        let mut removed = delete_project(dir, &project).await.unwrap();
        removed.sort();
        assert_eq!(removed, ["one", "two"]);
        assert!(dir.join("other.jsonl").exists());
        assert_eq!(fs::read_to_string(file).await.unwrap(), "keep");
        assert_eq!(
            load_recent(dir).await.unwrap(),
            BTreeMap::from([(canonical_root(dir), "other".into())])
        );
    }
}
