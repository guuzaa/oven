//! Draft bytes follow the update or action frame in metadata order.
//! Persisted messages are always metadata-only and read from the shared store.
use super::{HEADER, HistorySync, LIMIT, frame, history, read, write_frame};
use anyhow::Result;
use oven_app::{AppEventKind, Command, CommandResult, Input, QueuedInput, images};
use oven_llm::ImageRef;
use oven_proto::{
    Code, Report, codec,
    local::{Action, Update},
};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

type Data = Vec<Arc<[u8]>>;

fn input(value: &mut Input) -> Option<&mut [ImageRef]> {
    match value {
        Input::Images { images, .. } => Some(images),
        Input::Edit {
            images: Some(images),
            ..
        } if !images.is_empty() => Some(images),
        _ => None,
    }
}
fn event(value: &mut AppEventKind) -> Option<&mut [ImageRef]> {
    match value {
        AppEventKind::ImagesRejected { images, .. } => Some(images),
        AppEventKind::InputStarted(queued) => input(&mut queued.input),
        _ => None,
    }
}

fn action_images(action: &mut Action) -> Option<&mut [ImageRef]> {
    match action {
        Action::Apply(
            Command::Submit { input: value }
            | Command::SubmitHeadless { input: value }
            | Command::Schedule { input: value, .. },
        ) => input(value),
        _ => None,
    }
}
fn update_images(update: &mut Update) -> Vec<&mut [ImageRef]> {
    match update {
        Update::Ready { live, .. } => return live.iter_mut().filter_map(event).collect(),
        Update::Event { event: value, .. } => event(value),
        Update::Echo(QueuedInput { input: value, .. })
        | Update::Reply(Ok(
            CommandResult::Submitted(QueuedInput { input: value, .. })
            | CommandResult::Withdrawn(value),
        )) => input(value),
        _ => None,
    }
    .into_iter()
    .collect()
}

fn checked<'a>(
    groups: impl IntoIterator<Item = &'a mut [ImageRef]>,
) -> Result<Vec<&'a mut ImageRef>, Report> {
    let mut refs = Vec::new();
    let mut remaining = LIMIT;
    for group in groups {
        images::validate(group)?;
        for image in group {
            remaining = remaining.checked_sub(image.bytes).ok_or_else(|| {
                Report::new(Code::AttachmentFailed, "attachment payload too large")
            })?;
            refs.push(image);
        }
    }
    Ok(refs)
}

fn prepare<'a>(groups: impl IntoIterator<Item = &'a mut [ImageRef]>) -> Result<Data, Report> {
    checked(groups)?
        .into_iter()
        .map(|image| {
            let bytes = oven_proto::read_attachment(image)?;
            if bytes.len() != image.bytes {
                return Err(Report::new(
                    Code::AttachmentFailed,
                    "Image attachment length mismatch",
                ));
            }
            Ok(bytes)
        })
        .collect()
}

pub(crate) struct Packet {
    buf: Vec<u8>,
    data: Data,
}

pub(crate) fn prepare_action(action: &mut Action) -> Result<Packet, Report> {
    let data = prepare(action_images(action))?;
    let mut buf = frame();
    serde_json::to_writer(&mut buf, action)
        .map_err(|e| Report::new(Code::RequestFailed, e.to_string()))?;
    if buf.len() - HEADER > LIMIT {
        return Err(Report::new(
            Code::MessageTooLong,
            "Message exceeds the local 64 MiB limit. Shorten or split the message.",
        ));
    }
    Ok(Packet { buf, data })
}

pub(crate) async fn send_packet(w: &mut (impl AsyncWrite + Unpin), packet: Packet) -> Result<()> {
    write_frame(w, packet.buf).await?;
    send_data(w, packet.data).await
}

async fn send_data(w: &mut (impl AsyncWrite + Unpin), data: Data) -> Result<()> {
    for bytes in data {
        w.write_all(&bytes).await?;
    }
    Ok(())
}

pub async fn send_update(w: &mut (impl AsyncWrite + Unpin), update: Update) -> Result<()> {
    HistorySync::default().send_update(w, update).await
}

impl HistorySync {
    pub async fn send_update(
        &mut self,
        w: &mut (impl AsyncWrite + Unpin),
        mut update: Update,
    ) -> Result<()> {
        let data = prepare(update_images(&mut update))?;
        let mut buf = frame();
        self.prepare(&mut update, &mut buf)?;
        codec::encode_update(&mut buf, update)?;
        history::write_update(w, buf).await?;
        send_data(w, data).await
    }
}

async fn receive<'a>(
    r: &mut (impl AsyncRead + Unpin),
    groups: impl IntoIterator<Item = &'a mut [ImageRef]>,
) -> Result<()> {
    for image in checked(groups)? {
        let mut bytes = vec![0; image.bytes];
        r.read_exact(&mut bytes).await?;
        images::bind_draft(image, bytes)?;
    }
    Ok(())
}

pub async fn read_action(r: &mut (impl AsyncRead + Unpin)) -> Result<Action> {
    let mut action = read(r).await?;
    receive(r, action_images(&mut action)).await?;
    Ok(action)
}

pub(crate) async fn read_update(r: &mut (impl AsyncRead + Unpin)) -> Result<Update> {
    HistorySync::default().read_update(r).await
}

impl HistorySync {
    pub(crate) async fn read_update(&mut self, r: &mut (impl AsyncRead + Unpin)) -> Result<Update> {
        let (prefix, mut update) = {
            let buf = history::read_payload(r).await?;
            let (prefix, payload) = history::split_prefix(&buf);
            (prefix, codec::decode_update(payload)?)
        };
        receive(r, update_images(&mut update)).await?;
        if let Update::Ready { state, .. }
        | Update::State {
            state,
            same_history: false,
        } = &mut update
        {
            images::bind_history(state)?;
        }
        self.restore(&mut update, prefix)?;
        Ok(update)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inconsistent_length_is_rejected_before_writing_a_header() {
        let mut image = images::from_rgba(1, 1, vec![10, 40, 20, 255]).unwrap();
        image.bytes += 1;
        let mut action = Action::Apply(Command::Submit {
            input: Input::Images {
                text: String::new(),
                images: vec![image],
            },
        });
        assert!(prepare_action(&mut action).is_err());
    }

    #[test]
    fn action_overflow_includes_json_overhead_and_fails_before_sending() {
        let mut action = Action::Apply(Command::Submit {
            input: Input::Chat("x".repeat(LIMIT)),
        });
        let report = prepare_action(&mut action).err().unwrap();
        assert_eq!(report.code(), Code::MessageTooLong);
        assert!(report.to_string().contains("64 MiB"));
        let mut short = Action::Apply(Command::Submit {
            input: Input::Chat("hi".into()),
        });
        assert!(prepare_action(&mut short).is_ok());
    }

    #[tokio::test]
    async fn replay_and_rejection_carry_verified_drafts() {
        let image = images::from_rgba(1, 1, vec![10, 40, 20, 255]).unwrap();
        let event = AppEventKind::ImagesRejected {
            report: oven_proto::Report::new(oven_proto::Code::AttachmentFailed, "rejected"),
            text: "retry".into(),
            images: vec![image.clone()],
        };
        let mut packet = Vec::new();
        send_update(&mut packet, Update::Event { seq: 1, event })
            .await
            .unwrap();
        let Update::Event {
            event: AppEventKind::ImagesRejected { images, .. },
            ..
        } = read_update(&mut packet.as_slice()).await.unwrap()
        else {
            panic!()
        };
        assert_eq!(images[0].read().unwrap(), image.read().unwrap());
        *packet.last_mut().unwrap() ^= 1;
        assert!(read_update(&mut packet.as_slice()).await.is_err());
    }
}
