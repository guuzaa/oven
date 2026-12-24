//! Per-connection history synchronization. A reader publishes an update only
//! after validating every chunk and restoring any shared prefix.
use super::{HEADER, LIMIT, read_frame, write_frame};
use anyhow::{Result, ensure};
use oven_proto::{AppState, HistoryEntry, local::Update};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const APPEND: u8 = 3;
const CHUNKED: u8 = 4;
const MANIFEST_LEN: usize = 1 + size_of::<u32>();
const MAX_UPDATE: usize = 512 * 1024 * 1024;

#[derive(Default)]
pub struct HistorySync {
    session: Option<String>,
    pub(super) rows: Arc<[HistoryEntry]>,
}

impl HistorySync {
    pub(crate) fn from_state(state: &AppState) -> Self {
        Self {
            session: state.levels.session.id.clone(),
            rows: state.history.clone(),
        }
    }

    pub(super) fn is_prefix(&self, state: &AppState) -> bool {
        self.session == state.levels.session.id
            && self.rows.len() <= state.history.len()
            && self.rows.iter().zip(state.history.iter()).all(|(a, b)| {
                Arc::ptr_eq(&a.message, &b.message)
                    && a.timestamp == b.timestamp
                    && a.model == b.model
                    && a.thinking_ms == b.thinking_ms
            })
    }

    // Apply the same replacement on both ends so subsequent append frames
    // refer to the displayed prefix, even after several viewport jumps.
    fn patch(&mut self, indices: &[usize], history: &[HistoryEntry]) -> Result<()> {
        ensure!(
            !indices.is_empty()
                && indices.len() == history.len()
                && indices.windows(2).all(|w| w[0] < w[1])
                && indices.last().is_some_and(|i| *i < self.rows.len()),
            "invalid history page"
        );
        let rows = Arc::make_mut(&mut self.rows);
        for (&index, entry) in indices.iter().zip(history) {
            rows[index] = entry.clone();
        }
        Ok(())
    }

    pub(super) fn prepare(&mut self, update: &mut Update, buf: &mut Vec<u8>) -> Result<()> {
        if let Update::HistoryPage {
            indices, history, ..
        } = update
        {
            return self.patch(indices, history);
        }
        let Update::State {
            state,
            same_history: false,
        } = update
        else {
            if let Update::Ready { state, .. } = update {
                *self = Self::from_state(state);
            }
            return Ok(());
        };
        let next = Self::from_state(state);
        let len = self.rows.len();
        if len > 0 && state.history.len() > len && self.is_prefix(state) {
            buf.push(APPEND);
            buf.extend_from_slice(&(len as u32).to_be_bytes());
            state.history = Arc::from(&state.history[len..]);
        }
        *self = next;
        Ok(())
    }

    pub(super) fn restore(&mut self, update: &mut Update, prefix: Option<usize>) -> Result<()> {
        if let Some(len) = prefix {
            let Update::State {
                state,
                same_history: false,
            } = update
            else {
                anyhow::bail!("unexpected session history append")
            };
            ensure!(
                len > 0
                    && len == self.rows.len()
                    && self.session == state.levels.session.id
                    && !state.history.is_empty(),
                "session history prefix mismatch"
            );
            state.history = self
                .rows
                .iter()
                .chain(state.history.iter())
                .cloned()
                .collect();
        }
        if let Update::HistoryPage {
            indices, history, ..
        } = update
        {
            self.patch(indices, history)?;
            *history = self.rows.clone();
        }
        if let Update::Ready { state, .. }
        | Update::State {
            state,
            same_history: false,
        } = update
        {
            *self = Self::from_state(state);
        }
        Ok(())
    }
}

pub(super) async fn write_update(w: &mut (impl AsyncWrite + Unpin), buf: Vec<u8>) -> Result<()> {
    let payload = &buf[HEADER..];
    if payload.len() <= LIMIT {
        return write_frame(w, buf).await;
    }
    if payload.len() > MAX_UPDATE {
        let message = "Session update exceeds the local 512 MiB limit.";
        super::send(w, &Update::Error(message.into())).await?;
        anyhow::bail!(message);
    }
    w.write_u32(MANIFEST_LEN as u32).await?;
    w.write_u8(CHUNKED).await?;
    w.write_u32(payload.len() as u32).await?;
    for chunk in payload.chunks(LIMIT) {
        w.write_u32(chunk.len() as u32).await?;
        w.write_all(chunk).await?;
    }
    Ok(())
}

pub(super) async fn read_payload(r: &mut (impl AsyncRead + Unpin)) -> Result<Vec<u8>> {
    let buf = read_frame(r).await?;
    let [CHUNKED, a, b, c, d] = buf.as_slice() else {
        return Ok(buf);
    };
    let len = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
    ensure!(
        len > LIMIT && len <= MAX_UPDATE,
        "invalid session update size"
    );
    let mut payload = Vec::new();
    payload.try_reserve_exact(len)?;
    while payload.len() < len {
        let size = r.read_u32().await? as usize;
        ensure!(
            size == (len - payload.len()).min(LIMIT),
            "invalid session chunk size"
        );
        let start = payload.len();
        payload.resize(start + size, 0);
        r.read_exact(&mut payload[start..]).await?;
    }
    Ok(payload)
}

pub(super) fn split_prefix(buf: &[u8]) -> (Option<usize>, &[u8]) {
    match buf {
        [APPEND, a, b, c, d, rest @ ..] => {
            (Some(u32::from_be_bytes([*a, *b, *c, *d]) as usize), rest)
        }
        _ => (None, buf),
    }
}

#[cfg(test)]
mod tests {
    use super::{CHUNKED, LIMIT, MANIFEST_LEN, MAX_UPDATE, read_payload};

    #[tokio::test]
    async fn rejects_invalid_or_incomplete_chunks() {
        for (size, first) in [
            (LIMIT, 0),
            (MAX_UPDATE + 1, 0),
            (LIMIT + 1, 0),
            (LIMIT + 1, LIMIT + 1),
            (LIMIT + 1, LIMIT),
        ] {
            let mut bytes = (MANIFEST_LEN as u32).to_be_bytes().to_vec();
            bytes.push(CHUNKED);
            bytes.extend_from_slice(&(size as u32).to_be_bytes());
            bytes.extend_from_slice(&(first as u32).to_be_bytes());
            assert!(read_payload(&mut bytes.as_slice()).await.is_err());
        }
    }
}
