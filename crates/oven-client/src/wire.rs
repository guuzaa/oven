//! Private local endpoints and length-delimited frames. Always read in a
//! dedicated task: cancelling a partially read frame loses synchronization.
use anyhow::{Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{io, path::PathBuf};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const INITIAL_CAPACITY: usize = 128;
const HEADER: usize = size_of::<u32>();
const LIMIT: usize = 64 * 1024 * 1024;
pub const SERVER_ARG: &str = "--oven-session-server";

/// The selection is baked into both the frontend and its re-executed server.
pub const DEVELOPMENT: bool = cfg!(any(debug_assertions, feature = "dev-runtime"));
// Keep the same path length on platforms with short Unix socket paths.
pub const RUNTIME_DIR: &str = if DEVELOPMENT { "dev" } else { "run" };

fn home() -> Result<PathBuf> {
    oven_app::dirs::config_home().ok_or_else(|| anyhow::anyhow!("missing Oven home"))
}

/// Each scheduler owns its recovery database as well as its server lock.
pub fn schedule_home() -> Result<PathBuf> {
    if DEVELOPMENT { directory() } else { home() }
}

pub fn directory() -> Result<PathBuf> {
    runtime_directory(true)
}

fn runtime_directory(create: bool) -> Result<PathBuf> {
    let dir = home()?.join(RUNTIME_DIR);
    let meta = match dir.symlink_metadata() {
        Err(e) if create && e.kind() == io::ErrorKind::NotFound => {
            let mut builder = std::fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.recursive(true).create(&dir)?;
            dir.symlink_metadata()?
        }
        result => result?,
    };
    ensure!(meta.is_dir(), "Invalid Oven runtime directory");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: geteuid has no preconditions.
        ensure!(
            meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() },
            "Oven run directory must be private"
        );
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "Oven runtime directory cannot be a reparse point"
        );
    }
    Ok(dir)
}

fn frame() -> Vec<u8> {
    let mut frame = Vec::with_capacity(INITIAL_CAPACITY);
    frame.resize(HEADER, 0);
    frame
}

pub async fn send<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, msg: &T) -> Result<()> {
    let mut buf = frame();
    serde_json::to_writer(&mut buf, msg)?;
    write_frame(w, buf).await
}

async fn write_frame(w: &mut (impl AsyncWrite + Unpin), mut frame: Vec<u8>) -> Result<()> {
    let size = frame.len() - HEADER;
    ensure!(size <= LIMIT, "session frame too large");
    frame[..HEADER].copy_from_slice(&(size as u32).to_be_bytes());
    w.write_all(&frame).await?;
    Ok(())
}

pub async fn read<R: AsyncRead + Unpin, T: DeserializeOwned>(r: &mut R) -> Result<T> {
    serde_json::from_slice(&read_frame(r).await?)
        .map_err(|_| anyhow::anyhow!("invalid session message"))
}

async fn read_frame(r: &mut (impl AsyncRead + Unpin)) -> Result<Vec<u8>> {
    let size = r.read_u32().await? as usize;
    ensure!(size <= LIMIT, "session frame too large");
    let mut buf = vec![0; size];
    r.read_exact(&mut buf).await?;
    Ok(buf)
}

#[cfg(unix)]
pub type Stream = tokio::net::UnixStream;
#[cfg(windows)]
pub type Stream = tokio::net::windows::named_pipe::NamedPipeClient;

pub async fn connect() -> Result<Stream> {
    connect_endpoint("sessions").await
}

pub async fn connect_endpoint(name: &str) -> Result<Stream> {
    // Status and stop requests must leave a fresh profile untouched.
    let path = runtime_directory(false)?.join(name);
    #[cfg(unix)]
    {
        Ok(Stream::connect(path).await?)
    }
    #[cfg(windows)]
    {
        Ok(tokio::net::windows::named_pipe::ClientOptions::new()
            .open(std::fs::read_to_string(path)?)?)
    }
}

pub fn lock(name: &str) -> Result<std::fs::File> {
    let file = std::fs::File::options()
        .create(true)
        .write(true)
        .read(true)
        .truncate(false)
        .open(directory()?.join(name))?;
    file.try_lock().map_err(io::Error::from)?;
    Ok(file)
}

mod window;
pub use window::HistoryWindow;
mod history;
pub use history::HistorySync;
mod attachments;
pub(crate) use attachments::{prepare_action, read_update, send_packet};
pub use attachments::{read_action, send_update};

#[cfg(test)]
mod tests {
    //! Transport tests exercise the real frame and attachment paths.
    use super::{HEADER, HistorySync, LIMIT, read_update, send, send_update};
    use oven_app::images;
    use oven_llm::{ContentBlock, Message, Usage};
    use oven_proto::{
        AgentEvent, AgentEventEnvelope, AgentId, AppEventKind, AppState, HistoryEntry,
        ProviderView, SessionState, StreamEvent, TurnId,
        local::{Capabilities, Update},
    };
    use serde_json::{from_value, json, to_value};
    use std::{hint::black_box, sync::Arc, time::Instant};

    fn text() -> Update {
        Update::Event {
            seq: 12345,
            event: AppEventKind::Agent(AgentEventEnvelope {
                agent_id: AgentId(1),
                turn_id: TurnId(12),
                at: 1_797_755_000_000,
                elapsed_ms: 1345,
                event: AgentEvent::Stream(StreamEvent::TextDelta {
                    text: "hello 世界".into(),
                }),
            }),
        }
    }

    fn state(messages: impl IntoIterator<Item = Message>) -> Box<AppState> {
        let mut state: AppState = from_value(json!({
            "history": [], "levels": {
                "phase": {"kind":"idle"}, "agent_id":1, "subagents":[], "mode":"agent",
                "model":"test", "provider":ProviderView::default(), "configured_providers":[],
                "todos":{"items":[]}, "last_turn_usage":Usage::default(), "context_tokens":0,
                "session":SessionState::default(), "models":[]
            }
        }))
        .unwrap();
        state.history = messages
            .into_iter()
            .enumerate()
            .map(|(i, message)| HistoryEntry {
                message: message.into(),
                timestamp: 1_797_755_000_000 + i as u64,
                model: (i % 2 != 0).then(|| "openai/gpt-4.1".into()),
                thinking_ms: (i % 3 == 0).then_some(u64::MAX),
            })
            .collect();
        Box::new(state)
    }

    #[tokio::test]
    async fn paged_reader_replaces_only_requested_bodies_and_keeps_append_prefix() {
        let body = "流水🦀".repeat(400);
        let full = state((0..600).map(|i| Message::user_text(format!("{i} {body}"))));
        let mut window = super::HistoryWindow::default();
        let mut sender = HistorySync::default();
        let mut reader = HistorySync::default();
        let mut ready = Update::Ready {
            capabilities: None,
            supports_browser: false,
            state: full.clone(),
            live: vec![],
            notice: None,
            slash: vec![],
            seq: 0,
        };
        window.project(&mut ready);
        let mut bytes = vec![];
        sender.send_update(&mut bytes, ready).await.unwrap();
        let Update::Ready { state: initial, .. } =
            reader.read_update(&mut bytes.as_slice()).await.unwrap()
        else {
            panic!()
        };
        assert_eq!(initial.history.len(), 600);
        assert_eq!(initial.deferred_history.len(), 472);
        assert_eq!(initial.history[0].message.text().chars().count(), 220);
        assert_eq!(
            initial.history[599].message.text(),
            full.history[599].message.text()
        );
        assert!(window.reveal(usize::MAX).is_none());
        assert!(window.reveal(599).is_none());
        for index in [0, 303, 0] {
            let page = window.reveal(index).unwrap();
            bytes.clear();
            sender.send_update(&mut bytes, page).await.unwrap();
            let Update::HistoryPage {
                indices,
                history,
                deferred,
            } = reader.read_update(&mut bytes.as_slice()).await.unwrap()
            else {
                panic!()
            };
            assert!(indices.len() <= 256);
            assert!(deferred.binary_search(&index).is_err());
            assert_eq!(
                history[index].message.text(),
                full.history[index].message.text()
            );
            assert!(Arc::ptr_eq(
                &history[599].message,
                &initial.history[599].message
            ));
            assert!(window.reveal(index).is_none());
            if index == 303 {
                assert_eq!(history[0].message.text().chars().count(), 220);
            }
        }
        let mut next = full.clone();
        next.history = full
            .history
            .iter()
            .chain(&state([Message::assistant_text("done")]).history[..])
            .cloned()
            .collect();
        let mut append = Update::State {
            state: next,
            same_history: false,
        };
        window.project(&mut append);
        bytes.clear();
        sender.send_update(&mut bytes, append).await.unwrap();
        assert!(bytes.len() < 8192);
        let Update::State {
            state: appended, ..
        } = reader.read_update(&mut bytes.as_slice()).await.unwrap()
        else {
            panic!()
        };
        assert_eq!(appended.history.len(), 601);
        assert_eq!(
            appended.history[0].message.text(),
            full.history[0].message.text()
        );
        assert_eq!(appended.history[600].message.text(), "done");
        let mut rewind = Update::State {
            state: state([Message::user_text("replacement")]),
            same_history: false,
        };
        window.project(&mut rewind);
        assert!(window.reveal(303).is_none());
        let Update::State { state: new, .. } = rewind else {
            panic!()
        };
        assert!(new.deferred_history.is_empty());
        assert_eq!(new.history[0].message.text(), "replacement");
    }

    #[test]
    fn reading_an_oversized_page_survives_tail_rollover_by_count_or_bytes() {
        let earlier = "旧记录".repeat(240_000);
        let recent = "新消息".repeat(100);
        let full = state(
            (0..257).map(|i| Message::assistant_text(if i == 1 { &earlier } else { &recent })),
        );
        for added in [
            state((0..129).map(|_| Message::assistant_text(&recent))),
            state([Message::assistant_text("长回复".repeat(480_000))]),
        ] {
            let mut window = super::HistoryWindow::default();
            let mut update = Update::State {
                state: full.clone(),
                same_history: false,
            };
            window.project(&mut update);
            let Update::State { state: before, .. } = update else {
                panic!()
            };
            assert_eq!(before.history[1].message.text().chars().count(), 220);
            assert!(!before.deferred_history.contains(&256));
            let Some(Update::HistoryPage {
                indices, history, ..
            }) = window.reveal(1)
            else {
                panic!("missing requested history");
            };
            assert_eq!(indices, [1]);
            assert_eq!(history[0].message.text(), earlier);
            let mut next = full.clone();
            next.history = full
                .history
                .iter()
                .chain(added.history.iter())
                .cloned()
                .collect();
            let mut update = Update::State {
                state: next,
                same_history: false,
            };
            window.project(&mut update);
            let Update::State { state: after, .. } = update else {
                panic!()
            };
            assert!(after.deferred_history.contains(&256));
            assert!(!after.deferred_history.contains(&1));
            assert!(Arc::ptr_eq(
                &after.history[1].message,
                &full.history[1].message
            ));
            assert!(window.reveal(1).is_none());
            assert!(window.reveal(256).is_some());
        }
    }

    #[test]
    fn compacted_summary_is_available_even_when_nearby_pages_are_evicted() {
        let body = "summary".repeat(100);
        let mut full = state((0..600).map(|i| Message::user_text(format!("{i} {body}"))));
        full.levels.session.archive = Some(oven_proto::ContextArchive {
            segments: 1,
            first_prompt: "original".into(),
        });
        let mut window = super::HistoryWindow::default();
        let mut update = Update::State {
            state: full.clone(),
            same_history: false,
        };
        window.project(&mut update);
        let Update::State { state: initial, .. } = update else {
            panic!()
        };
        assert_eq!(
            initial.history[0].message.text(),
            full.history[0].message.text()
        );
        for index in [1, 310, 1] {
            let Some(Update::HistoryPage {
                indices, deferred, ..
            }) = window.reveal(index)
            else {
                panic!()
            };
            assert!(!indices.contains(&0));
            assert!(!deferred.contains(&0));
        }
    }

    #[test]
    fn short_conversations_with_large_messages_page_by_bytes() {
        let original = state([
            Message::user_text("大".repeat(800_000)),
            Message::assistant_text("old answer"),
            Message::user_text("follow-up"),
        ]);
        let mut window = super::HistoryWindow::default();
        let mut snapshot = Update::State {
            state: original.clone(),
            same_history: false,
        };
        window.project(&mut snapshot);
        let Update::State { state, .. } = snapshot else {
            panic!()
        };
        assert_eq!(state.deferred_history.as_ref(), &[0]);
        let Some(Update::HistoryPage { history, .. }) = window.reveal(0) else {
            panic!()
        };
        assert_eq!(
            history[0].message.text(),
            original.history[0].message.text()
        );
    }

    #[tokio::test]
    async fn snapshot_then_draft_then_delta_stay_in_sync() {
        let image = images::from_rgba(1, 1, vec![10, 40, 20, 255]).unwrap();
        let ready = Update::Ready {
            capabilities: Some(Capabilities { browser: true }),
            supports_browser: true,
            state: state([Message::user_text("question")]),
            live: vec![AppEventKind::ImagesRejected {
                report: oven_proto::Report::new(oven_proto::Code::AttachmentFailed, "rejected"),
                text: "retry".into(),
                images: vec![image.clone()],
            }],
            notice: None,
            slash: vec![],
            seq: 12344,
        };
        let mut bytes = Vec::new();
        send_update(&mut bytes, ready.clone()).await.unwrap();
        let payload_len = u32::from_be_bytes(bytes[..HEADER].try_into().unwrap()) as usize;
        assert_eq!(bytes.len(), HEADER + payload_len + image.bytes);
        send_update(&mut bytes, text()).await.unwrap();
        let mut reader = bytes.as_slice();
        let got = read_update(&mut reader).await.unwrap();
        assert_eq!(to_value(&got).unwrap(), to_value(&ready).unwrap());
        let Update::Ready { live, .. } = got else {
            panic!()
        };
        let AppEventKind::ImagesRejected { images, .. } = &live[0] else {
            panic!()
        };
        assert_eq!(images[0].read().unwrap(), image.read().unwrap());
        assert_eq!(
            to_value(read_update(&mut reader).await.unwrap()).unwrap(),
            to_value(text()).unwrap()
        );
        assert!(reader.is_empty());
    }

    #[tokio::test]
    async fn append_reuses_prefix_but_rewind_and_replacement_resend_history() {
        let mut sender = HistorySync::default();
        let mut receiver = HistorySync::default();
        let original = state([Message::user_text("x".repeat(8192))]);
        let mut grown = original.clone();
        let mut rows = original.history.to_vec();
        rows.push(state([Message::user_text("next")]).history[0].clone());
        grown.history = rows.into();
        let mut edited = grown.clone();
        Arc::make_mut(&mut edited.history)[0].timestamp += 1;
        for (source, append) in [
            (original.clone(), false),
            (grown.clone(), true),
            (original.clone(), false),
            (edited, false),
        ] {
            let update = Update::State {
                state: source,
                same_history: false,
            };
            let mut bytes = Vec::new();
            sender
                .send_update(&mut bytes, update.clone())
                .await
                .unwrap();
            assert_eq!(bytes.len() < 8192, append);
            if append {
                assert!(read_update(&mut bytes.as_slice()).await.is_err());
            }
            let got = receiver.read_update(&mut bytes.as_slice()).await.unwrap();
            assert_eq!(to_value(got).unwrap(), to_value(update).unwrap());
        }
    }

    #[tokio::test]
    async fn snapshot_boundaries_use_encoded_size_and_preserve_the_next_frame() {
        check_snapshot_boundary(true).await;
        check_snapshot_boundary(false).await;
    }

    async fn check_snapshot_boundary(ready: bool) {
        let message = |size| {
            let state = state([Message::user_text("x".repeat(size))]);
            if ready {
                Update::Ready {
                    capabilities: None,
                    supports_browser: true,
                    state,
                    live: vec![],
                    notice: None,
                    slash: vec![],
                    seq: 0,
                }
            } else {
                Update::State {
                    state,
                    same_history: false,
                }
            }
        };
        let mut sample = Vec::new();
        send_update(&mut sample, message(1024)).await.unwrap();
        let overhead = sample.len() - HEADER - 1024;
        for size in [LIMIT - 1, LIMIT, LIMIT + 1] {
            let mut bytes = Vec::new();
            send_update(&mut bytes, message(size - overhead))
                .await
                .unwrap();
            let first = u32::from_be_bytes(bytes[..HEADER].try_into().unwrap()) as usize;
            assert!(first <= LIMIT);
            assert_eq!(first == size, size <= LIMIT);
            send_update(&mut bytes, text()).await.unwrap();
            let mut reader = bytes.as_slice();
            let got = read_update(&mut reader).await.unwrap();
            assert_eq!(matches!(got, Update::Ready { .. }), ready);
            let (Update::Ready { state, .. } | Update::State { state, .. }) = got else {
                panic!()
            };
            let [ContentBlock::Text { text: body }] = state.history[0].message.content.as_slice()
            else {
                panic!()
            };
            assert_eq!(body.len(), size - overhead);
            assert!(body.bytes().all(|b| b == b'x'));
            assert_eq!(
                to_value(read_update(&mut reader).await.unwrap()).unwrap(),
                to_value(text()).unwrap()
            );
            assert!(reader.is_empty());
        }
    }

    // Include the frame header, validation, buffer copies and construction of owned UI state.
    #[tokio::test]
    #[ignore = "see docs/session-wire.md for the release benchmark"]
    async fn measure_update_round_trip() {
        let snapshot = Update::Ready {
            capabilities: None,
            supports_browser: false,
            state: state((0..1000).map(|i| match i % 4 {
                0 => Message::user_text(format!("请检查第 {i} 项的执行结果。")),
                1 => Message::assistant(vec![ContentBlock::tool_use(
                    format!("call-{i}"),
                    "file_read",
                    json!({"path":"src/main.rs","limit":100}),
                )]),
                2 => Message::tool_result(
                    format!("call-{}", i - 1),
                    "fn main() { println!(\"hello\"); }\n".repeat(30),
                    false,
                ),
                _ => Message::assistant_text("The file defines a main function.\n".repeat(8)),
            })),
            live: vec![],
            notice: None,
            slash: vec![],
            seq: 12344,
        };
        let delta = text();
        for binary in [false, true] {
            measure("delta", &delta, 10_000, binary).await;
            measure("history", &snapshot, 20, binary).await;
        }
    }

    async fn measure(name: &str, update: &Update, count: u128, binary: bool) {
        let mut bytes = Vec::new();
        let mut samples = [0; 9];
        for sample in &mut samples {
            let start = Instant::now();
            for _ in 0..count {
                bytes.clear();
                let msg = black_box(update).clone();
                if binary {
                    send_update(&mut bytes, msg).await.unwrap();
                } else {
                    send(&mut bytes, &msg).await.unwrap();
                }
                black_box(read_update(&mut bytes.as_slice()).await.unwrap());
            }
            *sample = start.elapsed().as_nanos() / count;
        }
        samples.sort_unstable();
        println!(
            "{name} rkyv={binary} {} bytes, {} ns/round trip",
            bytes.len(),
            samples[4]
        );
    }
}
