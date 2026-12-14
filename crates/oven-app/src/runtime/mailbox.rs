//! One ordered stream for submissions, withdrawals and live controls.
use crate::core::error::AppError;
use oven_proto::{Command, CommandResult};
use tokio::sync::{mpsc, oneshot};

type Reply = Result<CommandResult, AppError>;

pub(super) struct Envelope {
    pub command: Command,
    pub receipt: Option<oneshot::Sender<Reply>>,
}

#[derive(Clone)]
pub(crate) struct Mailbox(mpsc::UnboundedSender<Envelope>);

pub(super) fn channel() -> (Mailbox, mpsc::UnboundedReceiver<Envelope>) {
    let (tx, rx) = mpsc::unbounded_channel();
    (Mailbox(tx), rx)
}

impl Mailbox {
    pub(crate) fn post(&self, command: Command) {
        let _ = self.0.send(Envelope {
            command,
            receipt: None,
        });
    }

    pub(crate) async fn request(&self, command: Command) -> Reply {
        let (receipt, reply) = oneshot::channel();
        self.0
            .send(Envelope {
                command,
                receipt: Some(receipt),
            })
            .map_err(|_| AppError::ChannelClosed)?;
        reply.await.map_err(|_| AppError::ChannelClosed)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn closed_mailbox_rejects_commands_and_outstanding_receipts() {
        let (mailbox, mut rx) = channel();
        let (result, _) = tokio::join!(mailbox.request(Command::Rewind), async move {
            drop(rx.recv().await.unwrap());
        });
        assert!(matches!(result, Err(AppError::ChannelClosed)));
        assert!(matches!(
            mailbox.request(Command::Rewind).await,
            Err(AppError::ChannelClosed)
        ));
    }
}
