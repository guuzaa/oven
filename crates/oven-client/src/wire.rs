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

pub fn directory() -> Result<PathBuf> {
    let dir = oven_app::dirs::config_home()
        .ok_or_else(|| anyhow::anyhow!("missing Oven home"))?
        .join("run");
    #[cfg(windows)]
    std::fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        let meta = match dir.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(&dir)?;
                dir.symlink_metadata()?
            }
            result => result?,
        };
        // SAFETY: geteuid has no preconditions.
        ensure!(
            meta.is_dir() && meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() },
            "Oven run directory must be private"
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
    let path = directory()?.join("sessions");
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

mod attachments;
pub(crate) use attachments::{prepare_action, read_update, send_packet};
pub use attachments::{read_action, send_update};

#[cfg(test)]
mod tests {
    //! Transport tests exercise the real frame and attachment paths.
    use super::{HEADER, read_update, send, send_update};
    use oven_app::images;
    use oven_llm::{ContentBlock, Message, Usage};
    use oven_proto::{
        AgentEvent, AgentEventEnvelope, AgentId, AppEventKind, AppState, HistoryEntry,
        ProviderView, SessionState, StreamEvent, TurnId, local::Update,
    };
    use serde_json::{from_value, json, to_value};
    use std::{hint::black_box, time::Instant};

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
    async fn snapshot_then_draft_then_delta_stay_in_sync() {
        let image = images::from_rgba(1, 1, vec![10, 40, 20, 255]).unwrap();
        let ready = Update::Ready {
            supports_browser: true,
            state: state([Message::user_text("question")]),
            live: vec![AppEventKind::ImagesRejected {
                text: "retry".into(),
                images: vec![image.clone()],
                message: "rejected".into(),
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

    // Include the frame header, validation, buffer copies and construction of owned UI state.
    #[tokio::test]
    #[ignore = "see docs/session-wire.md for the release benchmark"]
    async fn measure_update_round_trip() {
        let snapshot = Update::Ready {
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
