use super::{CommandContext, CommandOutcome, SlashCommand};
use crate::core::error::AppError;

pub struct Exit;

impl SlashCommand for Exit {
    command_metadata!("exit", "End the session.");
    fn execute(
        &self,
        _cx: &mut CommandContext<'_>,
        _args: &str,
    ) -> Result<CommandOutcome, AppError> {
        Ok(CommandOutcome::Exit)
    }
}
