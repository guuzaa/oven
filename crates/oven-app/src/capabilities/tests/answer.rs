const USER_ANSWER_PREFIX: &str = "the user answered: ";
const USER_SKIPPED: &str = "the user skipped the question without answering";
const TRUNCATION_MARK: &str = "…";
const MAX_OPTIONS: usize = 4;

use super::*;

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

#[tokio::test]
async fn malformed_question_is_rejected_before_contacting_the_user() {
    use crate::capabilities::services::Invocation;
    use oven_host::{Operation, Services};
    let tool = JsTool::bundled("answer", Resources::new("."));
    let cx = test_context();
    let host = Invocation {
        tool: &tool,
        cx: &cx,
        cancelled: Default::default(),
    };
    let error = host
        .session(Operation::Ask, &json!({"options":[]}))
        .await
        .unwrap_err();
    assert!(error.contains("missing field `question`"), "{error}");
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
fn prompt_lengths_are_guidance_and_the_reply_limit_is_disclosed() {
    assert!(
        AnswerTool
            .description()
            .contains(&AnswerTool::MAX_ANSWER_CHARS.to_string())
    );
    let schema = AnswerTool.schema();
    let fields = &schema["properties"];
    let option = &fields["options"]["items"]["properties"];
    for (field, target) in [
        (&fields["question"], "60"),
        (&option["label"], "20"),
        (&option["description"], "40"),
    ] {
        assert_eq!(field["type"], "string");
        assert!(field["description"].as_str().unwrap().contains(target));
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
async fn the_answer_limit_counts_unicode_code_points() {
    let answer = "🦀".repeat(AnswerTool::MAX_ANSWER_CHARS);
    let outcome = answered(&answer).await;
    assert_eq!(outcome.detail.as_deref(), Some(answer.as_str()));
    let longer = answered(&format!("{answer}末")).await;
    let expected = format!(
        "{}{TRUNCATION_MARK}",
        "🦀".repeat(AnswerTool::MAX_ANSWER_CHARS - 1)
    );
    assert_eq!(longer.detail.as_deref(), Some(expected.as_str()));
}

#[tokio::test]
async fn a_pasted_answer_is_capped_before_it_reaches_the_model() {
    const TAIL: &str = "hidden tail";
    let (tx, mut rx) = mpsc::unbounded_channel::<(TurnId, PendingRequest)>();
    let answer = format!("{}{TAIL}", "x".repeat(AnswerTool::MAX_ANSWER_CHARS * 2));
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
        USER_ANSWER_PREFIX.chars().count() + AnswerTool::MAX_ANSWER_CHARS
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
async fn closing_the_question_channel_cancels_the_tool() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let pending = run_with(&tx, json!({"question": QUESTION}), test_context());
    let (result, ()) = tokio::join!(pending, async {
        drop(rx.recv().await.unwrap());
    });
    assert!(result.unwrap_err().is_cancelled());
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
