use super::{CommandContext, CommandOutcome, SlashCommand};
use crate::core::error::AppError;

pub struct Ask;

impl SlashCommand for Ask {
    fn name(&self) -> &'static str {
        "ask"
    }
    fn description(&self) -> &'static str {
        "Restrict writes and require approval for commands: /ask [on|off]"
    }
    fn execute(&self, cx: &mut CommandContext<'_>, args: &str) -> Result<CommandOutcome, AppError> {
        match args.trim().to_ascii_lowercase().as_str() {
            "" => Ok(CommandOutcome::Reply(format!(
                "ask restrictions: {}",
                if cx.agent()?.selection().ask() {
                    "on"
                } else {
                    "off"
                }
            ))),
            "on" => Ok(CommandOutcome::AskRestricted(true)),
            "off" => Ok(CommandOutcome::AskRestricted(false)),
            _ => Err(AppError::Runtime("usage: /ask [on|off]".into())),
        }
    }
}

pub struct Plan;

impl SlashCommand for Plan {
    fn name(&self) -> &'static str {
        "plan"
    }

    fn description(&self) -> &'static str {
        "Toggle planning: /plan [on|off]"
    }

    fn execute(&self, cx: &mut CommandContext<'_>, args: &str) -> Result<CommandOutcome, AppError> {
        match args.trim().to_ascii_lowercase().as_str() {
            "" => {
                let agent = cx.agent()?;
                Ok(CommandOutcome::Reply(format!(
                    "current mode: {} · planning {}\n{}",
                    agent.mode().label(),
                    if agent.selection().planning() {
                        "on"
                    } else {
                        "off"
                    },
                    agent.todos().summary()
                )))
            }
            "on" => Ok(CommandOutcome::Planning(true)),
            "off" => Ok(CommandOutcome::Planning(false)),
            _ => Err(AppError::Runtime("usage: /plan [on|off]".to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::subagent::Subagents;
    use crate::commands::test_support::{fresh_agent, with_context};
    use oven_llm::ProviderName;
    use oven_proto::{TodoItem, TodoList, TodoStatus};

    fn run(args: &str) -> Result<CommandOutcome, AppError> {
        with_context(ProviderName::Custom("mock".into()), |cx| {
            Plan.execute(cx, args)
        })
    }

    #[test]
    fn no_args_reports_current_mode_and_list() {
        let mut agent = fresh_agent(ProviderName::Custom("mock".into()));
        agent.set_todos(TodoList {
            items: vec![TodoItem {
                id: "a".into(),
                content: "one".into(),
                status: TodoStatus::Pending,
            }],
        });
        let subagents = Subagents::bare(agent.id(), agent.router_handle());
        let out = Plan
            .execute(&mut CommandContext::with_agent(&mut agent, &subagents), "")
            .unwrap();
        let CommandOutcome::Reply(text) = out else {
            panic!("expected Reply, got {out:?}");
        };
        assert!(text.contains("current mode: agent"));
        assert!(text.contains("1 todos (0 in_progress, 0 completed)"));
    }

    #[test]
    fn on_enables_planning() {
        let out = run("on").unwrap();
        assert!(matches!(out, CommandOutcome::Planning(true)));
    }

    #[test]
    fn off_disables_planning() {
        let out = run("OFF").unwrap();
        assert!(matches!(out, CommandOutcome::Planning(false)));
    }

    #[test]
    fn invalid_args_error() {
        let err = run("maybe").unwrap_err();
        assert!(err.to_string().contains("usage: /plan"));
    }
}
