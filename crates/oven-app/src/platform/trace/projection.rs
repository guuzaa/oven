use oven_proto::{
    AGENT_TARGET, AgentEvent, AgentEventEnvelope, StreamEvent, ToolEvent, ToolResult, TurnEvent,
};

/// Logs one event under the agent target, with the ids every line carries.
macro_rules! event {
    ($level:ident, $envelope:expr, $($field:tt)*) => {
        tracing::$level!(
            target: AGENT_TARGET,
            agent_id = $envelope.agent_id.0,
            turn_id = $envelope.turn_id.0,
            $($field)*
        )
    };
}

/// Logs one agent event.
pub fn project(envelope: &AgentEventEnvelope) {
    match &envelope.event {
        AgentEvent::Turn(event) => project_turn(envelope, event),
        AgentEvent::Stream(event) => project_stream(envelope, event),
        AgentEvent::Tool(event) => project_tool(envelope, event),
        AgentEvent::TodosChanged { todos } => {
            event!(info, envelope, items = todos.items.len(), "todos changed")
        }
        AgentEvent::Usage { usage, .. } => event!(
            info,
            envelope,
            input_tokens = usage.input_tokens,
            output_tokens = usage.output_tokens,
            cache_read_tokens = usage.cache_read_tokens,
            reasoning_tokens = usage.reasoning_tokens,
            "usage"
        ),
    }
}

fn project_turn(envelope: &AgentEventEnvelope, event: &TurnEvent) {
    match event {
        TurnEvent::Context { model, parent, .. } => {
            event!(info, envelope, model = %model, parent = ?parent, "turn context")
        }
        TurnEvent::Started => event!(info, envelope, "turn started"),
        TurnEvent::Prompt { text } => event!(trace, envelope, text = %text, "turn prompt"),
        TurnEvent::ToolDiscovery {
            window,
            reason,
            cache_hit_bps,
            ..
        } => event!(
            info,
            envelope,
            window,
            reason,
            ?cache_hit_bps,
            "tool discovery"
        ),
        TurnEvent::StepStarted { index, .. } => event!(info, envelope, index, "step started"),
        TurnEvent::StepFinished {
            index,
            stop,
            provider_ms,
            ..
        } => event!(
            info,
            envelope,
            index,
            stop = ?stop,
            provider_ms,
            "step finished"
        ),
        TurnEvent::StepRejected {
            index,
            error,
            stop_reason,
            blocks,
            usage,
            provider_ms,
        } => event!(
            warn,
            envelope,
            index,
            error = %error.message,
            stop_reason = ?stop_reason,
            blocks,
            input_tokens = usage.map(|usage| usage.input_tokens),
            output_tokens = usage.map(|usage| usage.output_tokens),
            provider_ms,
            "the reply cannot end the turn"
        ),
        TurnEvent::UserAppended { text, .. } => {
            event!(trace, envelope, text = %text, "user message appended")
        }
        TurnEvent::NoticeAppended { text } => {
            event!(trace, envelope, text = %text, "notice appended")
        }
        TurnEvent::Completed { usage, duration_ms } => event!(
            info,
            envelope,
            duration_ms,
            input_tokens = usage.input_tokens,
            output_tokens = usage.output_tokens,
            cache_read_tokens = usage.cache_read_tokens,
            reasoning_tokens = usage.reasoning_tokens,
            "turn completed"
        ),
        TurnEvent::ProviderRetried {
            retry,
            waited_ms,
            status,
        } => event!(
            info,
            envelope,
            retry,
            waited_ms,
            status = ?status,
            "provider asked again"
        ),
        TurnEvent::Cancelled { duration_ms } => {
            event!(info, envelope, duration_ms, "turn cancelled")
        }
        TurnEvent::Failed { error, duration_ms } => {
            event!(warn, envelope, duration_ms, error = %error.message, "turn failed")
        }
        TurnEvent::LoopLimitReached {
            request_id,
            max_iters,
        } => event!(
            warn,
            envelope,
            request_id = request_id.0,
            max_iters,
            "loop limit reached"
        ),
    }
}

fn project_stream(envelope: &AgentEventEnvelope, event: &StreamEvent) {
    match event {
        StreamEvent::TextDelta { text } => event!(trace, envelope, text = %text, "text delta"),
        StreamEvent::ThinkingDelta { text } => {
            event!(trace, envelope, text = %text, "thinking delta")
        }
        StreamEvent::ThinkingDone { duration_ms } => {
            event!(info, envelope, duration_ms, "thinking done")
        }
    }
}

fn project_tool(envelope: &AgentEventEnvelope, event: &ToolEvent) {
    match event {
        ToolEvent::ApprovalRequested {
            spec,
            request_id,
            call_id,
            name,
            view: _,
        } => event!(
            info,
            envelope,
            operation_id = ?spec.as_ref().map(|s|s.operation_id.0),
            request_id = request_id.0,
            call_id = call_id.0,
            name = %name,
            "tool approval requested"
        ),
        ToolEvent::Started {
            call_id,
            name,
            view,
        } => event!(
            info,
            envelope,
            call_id = call_id.0,
            name = %name,
            view = %view.summary,
            "tool started"
        ),
        ToolEvent::QuestionAsked {
            request_id,
            question,
        } => event!(
            info,
            envelope,
            request_id = request_id.0,
            question = %question.question,
            "tool asked a question"
        ),
        ToolEvent::OutputDelta {
            call_id,
            stream,
            text,
        } => event!(
            trace,
            envelope,
            call_id = call_id.0,
            stream = ?stream,
            text = %text,
            "tool output"
        ),
        ToolEvent::Finished {
            call_id,
            name,
            result,
            duration_ms,
            ..
        } => match result {
            ToolResult::Success { .. } => event!(
                info,
                envelope,
                call_id = call_id.0,
                name = %name,
                duration_ms,
                "tool finished"
            ),
            ToolResult::Failed { error, .. } => event!(
                warn,
                envelope,
                call_id = call_id.0,
                name = %name,
                duration_ms,
                error = %error,
                "tool failed"
            ),
            ToolResult::Rejected { reason } => event!(
                info,
                envelope,
                call_id = call_id.0,
                name = %name,
                reason = %reason,
                "tool rejected"
            ),
            ToolResult::Cancelled => {
                event!(info, envelope, call_id = call_id.0, name = %name, "tool cancelled")
            }
        },
    }
}
