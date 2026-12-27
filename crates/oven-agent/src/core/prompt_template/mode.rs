use oven_proto::AgentMode;

pub const PLAN_MODE_PROMPT: &str = include_str!("../../../../../runtime/prompts/plan.md");
pub const ASK_MODE_PROMPT: &str = include_str!("../../../../../runtime/prompts/ask.md");

pub fn compose_system(base: Option<&str>, mode: AgentMode) -> Option<String> {
    let (id, overlay) = match mode {
        AgentMode::Agent | AgentMode::Ptc | AgentMode::Custom(_) => return base.map(str::to_owned),
        AgentMode::Plan => ("mode.plan", PLAN_MODE_PROMPT),
        AgentMode::Ask => ("mode.ask", ASK_MODE_PROMPT),
    };
    let mut out = base.unwrap_or_default().to_owned();
    super::append_section(&mut out, id, format_args!("{overlay}"));
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_system_default_vs_plan() {
        assert_eq!(compose_system(None, AgentMode::Agent), None);
        assert_eq!(
            compose_system(None, AgentMode::Plan).as_deref(),
            Some(PLAN_MODE_PROMPT)
        );
        assert_eq!(
            compose_system(Some("base"), AgentMode::Agent).as_deref(),
            Some("base")
        );
        assert_eq!(
            compose_system(Some("base"), AgentMode::Plan),
            Some(format!("base\n\n{PLAN_MODE_PROMPT}"))
        );
    }

    #[test]
    fn mode_system_omits_the_checklist() {
        let out = compose_system(Some("base"), AgentMode::Plan).unwrap();
        assert!(!out.contains("## Current TODO list"));
        assert!(!out.contains("<reminder>"));
    }

    #[test]
    fn plan_reminder_is_wrapped_for_a_user_message() {
        const PLAN_REMINDER: &str = include_str!("../../../../../runtime/prompts/plan_reminder.md");
        let mut lines = PLAN_REMINDER.trim_end().lines();
        assert_eq!(lines.next(), Some("<reminder>"));
        assert_eq!(lines.next_back(), Some("</reminder>"));
        assert!(PLAN_REMINDER.contains("todo_write"));
    }
}
