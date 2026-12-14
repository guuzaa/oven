use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::Arc;

use super::labeled;
use oven_agent::{Tool, ToolCaps, ToolOutcome, TurnContext};
use oven_proto::AgentError;
use oven_proto::{AnswerResponse, Question, QuestionOption, ToolView};

const USER_ANSWER_PREFIX: &str = "the user answered: ";
const USER_SKIPPED: &str = "the user skipped the question without answering";
const TRUNCATION_MARK: &str = "…";
const MAX_OPTIONS: usize = 4;
/// The answer becomes a tool result in the conversation, and the user can paste
/// into it, so its length is capped.
const MAX_ANSWER_CHARS: usize = 4000;

#[derive(Deserialize)]
struct AnswerArgs {
    question: String,
    #[serde(default)]
    options: Vec<QuestionOption>,
}

/// Puts a question to the user and returns their answer, blocking the turn
/// until they reply.
pub struct AnswerTool;

impl AnswerTool {
    pub const NAME: &'static str = "answer";
    pub const VERB: &'static str = "Asked";

    /// Recover a reply from a saved tool result, which has no live detail field.
    pub fn reply_from_output(output: &str) -> Option<&str> {
        output.strip_prefix(USER_ANSWER_PREFIX)
    }

    pub fn was_skipped(output: &str) -> bool {
        output == USER_SKIPPED
    }

    pub fn view_input(input: &Value) -> ToolView {
        labeled(Self::VERB, input, "question")
    }

    /// Keep the full prompt so the frontend can wrap and page through it.
    pub fn parse(value: &Value) -> Result<Question, String> {
        let args = AnswerArgs::deserialize(value).map_err(|e| format!("answer: {e}"))?;
        let question = args.question.trim();
        if question.is_empty() {
            return Err("answer: empty question".into());
        }
        if args.options.len() > MAX_OPTIONS {
            return Err(format!("answer: too many options (max {MAX_OPTIONS})"));
        }
        let mut options = Vec::with_capacity(args.options.len());
        for option in args.options {
            let label = option.label.trim();
            if label.is_empty() {
                return Err("answer: empty option label".into());
            }
            options.push(QuestionOption {
                label: label.to_owned(),
                description: option
                    .description
                    .map(|text| text.trim().to_owned())
                    .filter(|text| !text.is_empty()),
            });
        }
        Ok(Question {
            question: question.to_owned(),
            options,
        })
    }
}

#[async_trait]
impl Tool for AnswerTool {
    fn name(&self) -> &str {
        Self::NAME
    }

    fn view(&self, input: &Value) -> ToolView {
        Self::view_input(input)
    }

    fn caps(&self) -> ToolCaps {
        // A frontend shows one question at a time: a second one asked while
        // the first waits would replace it and strand the answer.
        ToolCaps {
            exclusive: true,
            ..Default::default()
        }
    }

    fn description(&self) -> &'static str {
        "Ask the user a question and wait for their answer. Use it when the request\n\
         is ambiguous, when a choice changes what you are about to build, or before\n\
         something hard to undo. Offer the two to four concrete answers you are\n\
         choosing between. Put choices in the options array and keep them out of the\n\
         question text. The user can always type a different answer. Keep the\n\
         question short and specific. Do not use it to report progress or to ask\n\
         for permission to run a tool."
    }

    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type": "object",
            "required": ["question"],
            "additionalProperties": false,
            "properties": {
                "question": {
                    "type": "string",
                    "minLength": 1,
                    "description": "The question, shown to the user verbatim."
                },
                "options": {
                    "type": "array",
                    "maxItems": MAX_OPTIONS,
                    "description": "Concrete answers to choose from. Omit to ask for free text.",
                    "items": {
                        "type": "object",
                        "required": ["label"],
                        "additionalProperties": false,
                        "properties": {
                            "label": {
                                "type": "string",
                                "minLength": 1
                            },
                            "description": {
                                "type": "string"
                            }
                        }
                    }
                }
            }
        }))
    }

    async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let question = Self::parse(args).map_err(AgentError::from)?;
        match cx.ask(question).await? {
            AnswerResponse::Answered { answer } => {
                let answer = clamp(&answer, MAX_ANSWER_CHARS);
                Ok(ToolOutcome {
                    output: format!("{USER_ANSWER_PREFIX}{answer}"),
                    detail: Some(answer),
                })
            }
            AnswerResponse::Declined => Ok(USER_SKIPPED.into()),
        }
    }
}

/// `text` cut to `max` characters, marked by a trailing ellipsis when it was.
fn clamp(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut clamped: String = text.chars().take(max.saturating_sub(1)).collect();
    clamped.push_str(TRUNCATION_MARK);
    clamped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::tools::test_context;
    use oven_agent::{NO_USER_TO_ANSWER, PendingRequest, UserRequest};
    use oven_proto::TurnId;
    use serde_json::json;
    use std::sync::Arc;
    use tokio::sync::{mpsc, oneshot};

    const QUESTION: &str = "which database?";
    const ANSWER: &str = "postgres";

    fn parsed(value: Value) -> Question {
        AnswerTool::parse(&value).unwrap()
    }

    async fn run_with(
        tx: &mpsc::UnboundedSender<(TurnId, PendingRequest)>,
        args: Value,
        cx: TurnContext,
    ) -> Result<ToolOutcome, AgentError> {
        let cx = cx.with_requests(Arc::new(tx.clone()));
        AnswerTool.run(&args, &cx).await
    }

    /// The outcome of a question the user answered with `answer`.
    async fn answered(answer: &str) -> ToolOutcome {
        replied(AnswerResponse::Answered {
            answer: answer.to_string(),
        })
        .await
    }

    /// The outcome of a question the user declined to answer.
    async fn declined() -> ToolOutcome {
        replied(AnswerResponse::Declined).await
    }

    async fn replied(response: AnswerResponse) -> ToolOutcome {
        let (tx, mut rx) = mpsc::unbounded_channel::<(TurnId, PendingRequest)>();
        let asker = tokio::spawn(async move {
            asked(rx.recv().await.unwrap().1)
                .responder
                .send(response)
                .unwrap();
        });
        let outcome = run_with(&tx, json!({ "question": QUESTION }), test_context())
            .await
            .unwrap();
        asker.await.unwrap();
        outcome
    }

    /// The parts of a question a test checks and answers with.
    struct Asked {
        question: Question,
        responder: oneshot::Sender<AnswerResponse>,
    }

    fn asked(request: PendingRequest) -> Asked {
        match request.request {
            UserRequest::Question {
                question,
                responder,
            } => Asked {
                question,
                responder,
            },
            _ => panic!("the answer tool must ask a question"),
        }
    }

    #[test]
    fn question_without_options_is_free_form() {
        let question = parsed(json!({ "question": "  which database?  " }));
        assert_eq!(question.question, "which database?");
        assert!(question.options.is_empty());
    }

    #[test]
    fn options_keep_labels_and_trim_descriptions() {
        let question = parsed(json!({
            "question": "which database?",
            "options": [
                { "label": " postgres ", "description": " relational " },
                { "label": "sqlite" }
            ]
        }));
        assert_eq!(question.options.len(), 2);
        assert_eq!(question.options[0].label, "postgres");
        assert_eq!(
            question.options[0].description.as_deref(),
            Some("relational")
        );
        assert_eq!(question.options[1].description, None);
    }

    #[test]
    fn blank_description_becomes_none() {
        let question = parsed(json!({
            "question": "q",
            "options": [{ "label": "yes", "description": "   " }]
        }));
        assert_eq!(question.options[0].description, None);
    }

    #[test]
    fn missing_question_is_rejected() {
        assert!(AnswerTool::parse(&json!({ "options": [] })).is_err());
    }

    #[test]
    fn blank_question_is_rejected() {
        assert!(AnswerTool::parse(&json!({ "question": "   " })).is_err());
    }

    #[test]
    fn blank_label_is_rejected() {
        let error = AnswerTool::parse(&json!({
            "question": "q",
            "options": [{ "label": " " }]
        }))
        .unwrap_err();
        assert_eq!(error, "answer: empty option label");
    }

    #[test]
    fn too_many_options_are_rejected() {
        let options: Vec<Value> = (0..=MAX_OPTIONS)
            .map(|i| json!({ "label": format!("option {i}") }))
            .collect();
        assert!(AnswerTool::parse(&json!({ "question": "q", "options": options })).is_err());
    }

    #[test]
    fn long_prompt_fields_retain_their_full_text() {
        let question = "问题".repeat(600);
        let label = "选项".repeat(40);
        let description = "说明".repeat(150);
        let prompt = parsed(json!({
            "question": question,
            "options": [{ "label": label, "description": description }]
        }));
        assert_eq!(prompt.question, question);
        assert_eq!(prompt.options[0].label, label);
        assert_eq!(
            prompt.options[0].description.as_deref(),
            Some(description.as_str())
        );
    }

    #[test]
    fn schema_allows_long_prompt_fields() {
        let schema = AnswerTool.schema();
        let fields = &schema["properties"];
        let option = &fields["options"]["items"]["properties"];
        for field in [
            &fields["question"],
            &option["label"],
            &option["description"],
        ] {
            assert_eq!(field["type"], "string");
            assert!(field.get("maxLength").is_none());
        }
    }

    #[test]
    fn the_question_is_shown_on_its_own_row() {
        let view = AnswerTool::view_input(&json!({
            "question": QUESTION,
            "options": [{ "label": ANSWER }]
        }));
        assert_eq!(view.summary, format!("{} {QUESTION}", AnswerTool::VERB));
        assert!(view.collapse);
        assert_eq!(view.detail, None);
    }

    #[test]
    fn view_falls_back_without_a_question() {
        let view = AnswerTool::view_input(&json!({ "options": [{ "label": ANSWER }] }));
        assert_eq!(view.summary, AnswerTool::VERB);
    }

    #[tokio::test]
    async fn the_answer_becomes_the_calls_detail() {
        let outcome = answered(ANSWER).await;
        assert_eq!(outcome.detail.as_deref(), Some(ANSWER));
        assert_eq!(outcome.output, format!("{USER_ANSWER_PREFIX}{ANSWER}"));
    }

    #[tokio::test]
    async fn a_call_the_user_declined_keeps_no_detail() {
        let outcome = declined().await;
        assert_eq!(outcome.output, USER_SKIPPED);
        assert_eq!(outcome.detail, None);
    }

    #[tokio::test]
    async fn returns_what_the_user_picked() {
        let outcome = answered(ANSWER).await;
        assert_eq!(outcome.output, format!("{USER_ANSWER_PREFIX}{ANSWER}"));
    }

    #[tokio::test]
    async fn a_verbose_question_still_reaches_the_user() {
        let (tx, mut rx) = mpsc::unbounded_channel::<(TurnId, PendingRequest)>();
        let verbose = format!("{}last word", "context ".repeat(1000));
        let expected = verbose.clone();
        let asker = tokio::spawn(async move {
            let asked = asked(rx.recv().await.unwrap().1);
            assert_eq!(asked.question.question, expected);
            asked
                .responder
                .send(AnswerResponse::Answered {
                    answer: ANSWER.into(),
                })
                .unwrap();
        });
        let outcome = run_with(&tx, json!({ "question": verbose }), test_context())
            .await
            .unwrap();
        assert_eq!(outcome.output, format!("{USER_ANSWER_PREFIX}{ANSWER}"));
        asker.await.unwrap();
    }

    #[tokio::test]
    async fn a_pasted_answer_is_capped_before_it_reaches_the_model() {
        const TAIL: &str = "hidden tail";
        let (tx, mut rx) = mpsc::unbounded_channel::<(TurnId, PendingRequest)>();
        let answer = format!("{}{TAIL}", "x".repeat(MAX_ANSWER_CHARS * 2));
        let asker = tokio::spawn(async move {
            asked(rx.recv().await.unwrap().1)
                .responder
                .send(AnswerResponse::Answered { answer })
                .unwrap();
        });
        let outcome = run_with(&tx, json!({ "question": QUESTION }), test_context())
            .await
            .unwrap();
        assert_eq!(
            outcome.output.chars().count(),
            USER_ANSWER_PREFIX.chars().count() + MAX_ANSWER_CHARS
        );
        assert!(outcome.output.ends_with(TRUNCATION_MARK));
        assert!(
            !outcome.output.contains(TAIL),
            "the pasted tail must be cut"
        );
        asker.await.unwrap();
    }

    #[tokio::test]
    async fn without_a_frontend_the_tool_fails() {
        let error = AnswerTool
            .run(&json!({ "question": QUESTION }), &test_context())
            .await
            .unwrap_err();
        assert_eq!(error.message, NO_USER_TO_ANSWER);
    }

    #[tokio::test]
    async fn a_cancelled_turn_stops_waiting() {
        let (tx, _rx) = mpsc::unbounded_channel();
        let cx = test_context();
        cx.cancellation.cancel();
        let error = run_with(&tx, json!({ "question": QUESTION }), cx)
            .await
            .unwrap_err();
        assert!(error.is_cancelled());
    }

    #[tokio::test]
    async fn malformed_arguments_never_reach_the_user() {
        let (tx, mut rx) = mpsc::unbounded_channel::<(TurnId, PendingRequest)>();
        assert!(
            run_with(&tx, json!({ "question": "   " }), test_context())
                .await
                .is_err()
        );
        assert!(rx.try_recv().is_err());
    }
}
