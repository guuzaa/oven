use oven_proto::AgentMode;

use super::{CommandContext, CommandOutcome, SlashCommand};
use crate::core::error::AppError;

pub struct Plan;

impl SlashCommand for Plan {
    fn name(&self) -> &'static str {
        "plan"
    }

    fn description(&self) -> &'static str {
        "Switch plan mode: /plan [on|off]"
    }

    fn execute(&self, cx: &mut CommandContext<'_>, args: &str) -> Result<CommandOutcome, AppError> {
        match args.trim().to_ascii_lowercase().as_str() {
            "" => {
                let agent = cx.agent()?;
                Ok(CommandOutcome::Reply(format!(
                    "current mode: {}\n{}",
                    agent.mode().label(),
                    agent.todos().summary()
                )))
            }
            "on" => Ok(CommandOutcome::ModeChanged {
                mode: AgentMode::Plan,
            }),
            "off" => Ok(CommandOutcome::ModeChanged {
                mode: AgentMode::Agent,
            }),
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
    fn on_requests_plan_mode() {
        let out = run("on").unwrap();
        assert!(matches!(
            out,
            CommandOutcome::ModeChanged {
                mode: AgentMode::Plan
            }
        ));
    }

    #[test]
    fn off_requests_default_mode() {
        let out = run("OFF").unwrap();
        assert!(matches!(
            out,
            CommandOutcome::ModeChanged {
                mode: AgentMode::Agent
            }
        ));
    }

    #[test]
    fn invalid_args_error() {
        let err = run("maybe").unwrap_err();
        assert!(err.to_string().contains("usage: /plan"));
    }
}
