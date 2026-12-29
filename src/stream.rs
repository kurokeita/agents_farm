use std::collections::BTreeSet;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::review::{Finding, FixResult};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Done,
    Blocked,
    Failed,
    /// By the dev's Pause or Stop. An agent never reports it.
    Interrupted,
    /// An agent never reports it. Only the Notice tells it from a failure.
    #[serde(rename(serialize = "failed"), skip_deserializing)]
    MissingSkill,
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Status::Done => "done",
            Status::Blocked => "blocked",
            Status::Failed => "failed",
            Status::Interrupted => "interrupted",
            Status::MissingSkill => "missing skill",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Outcome {
    pub status: Status,
    pub summary: String,
    /// Of the Draft PR stage.
    #[serde(rename = "pullRequest", skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<String>,
    /// Of the Review and Judge stages.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
    /// Of the Fix stage.
    #[serde(
        default,
        deserialize_with = "readable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub fixes: Vec<FixResult>,
    /// Of the first stage of a rework run.
    #[serde(
        default,
        deserialize_with = "readable",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub rows: Vec<RowResult>,
    /// Of the browser checks. Strict, unlike the fixes: an entry left out could be one that failed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub criteria: Vec<CriterionResult>,
    /// Of the final browser check: a file that the host can use, by its path in the run's folder.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip: Option<PathBuf>,
    /// Why there is no such file. From the host, never from the agent.
    #[serde(rename = "clipFailed", skip_serializing_if = "Option::is_none")]
    pub clip_failed: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct CriterionResult {
    criterion: String,
    passed: bool,
    reason: Option<String>,
}

impl CriterionResult {
    /// On one line, since the text of a work item could otherwise read as a prompt's own.
    pub fn line(&self) -> String {
        let reason = self.reason.as_deref().unwrap_or("no reason given");
        let line = format!("- {}: {reason}", self.criterion);
        line.split_whitespace().collect::<Vec<_>>().join(" ") + "\n"
    }
}

/// What became of one picked row.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct RowResult {
    /// Its place among the rows that the run was started with, from 1.
    pub row: usize,
    pub result: RowEnd,
    #[serde(default)]
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// What a fixed review thread gets as an answer, once the dev agrees.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum RowEnd {
    Fixed,
    Skipped,
    Failed,
}

impl RowEnd {
    pub fn name(self) -> &'static str {
        match self {
            RowEnd::Fixed => "fixed",
            RowEnd::Skipped => "skipped",
            RowEnd::Failed => "failed",
        }
    }
}

/// The agent writes them without a schema. A bad entry must not fail a stage that did its work.
fn readable<'de, D: Deserializer<'de>, T: DeserializeOwned>(list: D) -> Result<Vec<T>, D::Error> {
    let list = Value::deserialize(list)?;
    let list = list.as_array().into_iter().flatten();
    Ok(list
        .filter_map(|entry| T::deserialize(entry).ok())
        .collect())
}

impl Outcome {
    pub fn new(status: Status, summary: impl Into<String>) -> Outcome {
        Outcome {
            status,
            summary: summary.into(),
            pull_request: None,
            findings: vec![],
            fixes: vec![],
            rows: vec![],
            criteria: vec![],
            clip: None,
            clip_failed: None,
        }
    }

    pub fn failing_criteria(&self) -> String {
        let failing = self.criteria.iter().filter(|c| !c.passed);
        failing.map(CriterionResult::line).collect()
    }

    pub fn missing_skill(skill: &str) -> Outcome {
        let summary = format!(
            "The agent did not load the skill `{skill}`, which this stage needs, so the factory \
             ended it before it began. Make sure that Claude Code loads the skill in the run's own \
             worktree, then retry the stage."
        );
        Outcome::new(Status::MissingSkill, summary)
    }

    pub fn interrupted() -> Outcome {
        Outcome::new(Status::Interrupted, "The dev interrupted the agent.")
    }
}

#[derive(Serialize, PartialEq, Debug)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum Event {
    StageStart,
    StageEnd {
        outcome: Outcome,
    },
    /// Token-level text of the message in progress.
    Text {
        text: String,
    },
    Message {
        role: String,
        text: String,
    },
    ToolCall {
        id: String,
        name: String,
        input: Value,
    },
    ToolResult {
        id: String,
        content: Value,
        error: bool,
    },
    /// A summary of the agent's thinking.
    Thinking {
        text: String,
    },
    /// A line with nothing to show, such as empty thinking: it only proves that the agent is alive.
    Activity,
}

impl Event {
    /// Not a message: the CLI reports an API or login error as one of the assistant. What the agent
    /// itself says is streamed first.
    pub fn is_from_the_agent(&self) -> bool {
        matches!(
            self,
            Event::Text { .. } | Event::Thinking { .. } | Event::ToolCall { .. }
        )
    }
}

#[derive(Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub question: String,
    #[serde(default)]
    pub header: String,
    pub options: Vec<AnswerOption>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct AnswerOption {
    label: String,
    #[serde(default)]
    description: String,
}

/// One `AskUserQuestion` call.
#[derive(PartialEq, Debug)]
pub struct Asking {
    pub request_id: String,
    pub questions: Vec<Question>,
    /// As it came, since it goes back with the answers.
    pub input: Value,
}

#[derive(PartialEq, Debug)]
pub enum Line {
    /// Empty for every line the host has no use for, unknown types included.
    Events(Vec<Event>),
    Init {
        skills: Vec<String>,
    },
    Asking(Asking),
    /// A request that never reaches the dev. The agent reads the reason.
    Denied {
        request_id: String,
        reason: &'static str,
    },
    /// An interrupt ended the turn that was asking, so no answer can reach it any more.
    AskingCanceled,
    /// The echo of a line of the host's, which comes when the agent reads that line.
    Read {
        uuid: String,
        events: Vec<Event>,
    },
    BackgroundTasks(BTreeSet<String>),
    /// The id of a task that the agent waited for until now. An interrupt or a timeout moved it.
    MovedToBackground(String),
    /// `None` when the turn ended well and carried no outcome.
    Result(Result<Option<Outcome>, String>),
}

const NO_PERMISSION: &str = "The factory grants no permission prompts. Go on without this call, \
    or end with a blocked outcome that names it.";
const UNREADABLE_QUESTION: &str = "The factory could not read the questions, so the dev has not \
    seen them. Ask again with 1 to 4 questions, each with its text, header and options.";

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_string()
}

fn block_event(role: &str, block: &Value) -> Option<Event> {
    match block["type"].as_str()? {
        "text" => Some(Event::Message {
            role: role.into(),
            text: text(&block["text"]),
        }),
        "thinking" => Some(text(&block["thinking"]))
            .filter(|text| !text.is_empty())
            .map(|text| Event::Thinking { text }),
        "tool_use" => Some(Event::ToolCall {
            id: text(&block["id"]),
            name: text(&block["name"]),
            input: block["input"].clone(),
        }),
        "tool_result" => Some(Event::ToolResult {
            id: text(&block["tool_use_id"]),
            content: block["content"].clone(),
            error: block["is_error"] == true,
        }),
        _ => None,
    }
}

fn message_events(role: &str, content: &Value) -> Vec<Event> {
    match content {
        Value::String(text) => vec![Event::Message {
            role: role.into(),
            text: text.clone(),
        }],
        Value::Array(blocks) => blocks.iter().filter_map(|b| block_event(role, b)).collect(),
        _ => vec![],
    }
}

fn outcome(result: &Value) -> Result<Option<Outcome>, String> {
    if result["is_error"] == true || result["subtype"] != "success" {
        return Err(format!(
            "the turn ended with an error: {} {}",
            text(&result["subtype"]),
            text(&result["result"])
        ));
    }
    serde_json::from_value(result["structured_output"].clone())
        .map_err(|e| format!("the agent's outcome is invalid: {e}"))
}

/// The CLI writes half an escape pair where it cut a text inside an emoji, and serde_json refuses it.
fn without_half_pairs(line: &[u8]) -> Vec<u8> {
    let escaped = |at: usize| {
        let digits = line.get(at..at + 6)?.strip_prefix(b"\\u")?;
        u16::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    };
    let mut whole = line.to_vec();
    let mut at = 0;
    while at < line.len() {
        at += match (escaped(at), escaped(at + 6)) {
            (Some(0xD800..=0xDBFF), Some(0xDC00..=0xDFFF)) => 12,
            (Some(0xD800..=0xDFFF), _) => {
                whole[at..at + 6].copy_from_slice(b"\\ufffd");
                6
            }
            _ if line[at] == b'\\' => 2,
            _ => 1,
        };
    }
    whole
}

pub fn parse(line: &[u8]) -> Line {
    let message: Value = serde_json::from_slice(line)
        .or_else(|_| serde_json::from_slice(&without_half_pairs(line)))
        .unwrap_or_default();
    match message["type"].as_str() {
        Some("system") if message["subtype"] == "init" => Line::Init {
            skills: serde_json::from_value(message["skills"].clone()).unwrap_or_default(),
        },
        Some("system") if message["subtype"] == "background_tasks_changed" => {
            let tasks = message["tasks"].as_array().into_iter().flatten();
            Line::BackgroundTasks(tasks.map(|task| text(&task["task_id"])).collect())
        }
        Some("system")
            if message["subtype"] == "task_updated"
                && message["patch"]["is_backgrounded"] == true =>
        {
            Line::MovedToBackground(text(&message["task_id"]))
        }
        Some("user") if message["isReplay"] == true => {
            // Only the dev's feedback has an origin. The prompt goes out without one.
            let from_dev = message["origin"]["kind"] == "human";
            let role = if from_dev { "dev" } else { "user" };
            Line::Read {
                uuid: text(&message["uuid"]),
                events: message_events(role, &message["message"]["content"]),
            }
        }
        Some(role @ ("assistant" | "user")) => {
            Line::Events(message_events(role, &message["message"]["content"]))
        }
        Some("stream_event") => {
            let delta = &message["event"]["delta"];
            let token = (delta["type"] == "text_delta").then(|| Event::Text {
                text: text(&delta["text"]),
            });
            Line::Events(token.into_iter().collect())
        }
        Some("control_request") if message["request"]["subtype"] == "can_use_tool" => {
            let request_id = text(&message["request_id"]);
            if message["request"]["tool_name"] != "AskUserQuestion" {
                return Line::Denied {
                    request_id,
                    reason: NO_PERMISSION,
                };
            }
            let input = message["request"]["input"].clone();
            match serde_json::from_value::<Vec<Question>>(input["questions"].clone()) {
                Ok(questions) if !questions.is_empty() => Line::Asking(Asking {
                    request_id,
                    questions,
                    input,
                }),
                _ => Line::Denied {
                    request_id,
                    reason: UNREADABLE_QUESTION,
                },
            }
        }
        Some("control_cancel_request") => Line::AskingCanceled,
        Some("result") => Line::Result(outcome(&message)),
        _ => Line::Events(vec![]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::recording::seen;
    use serde_json::json;

    const RECORDED: &str = include_str!("../fakes/fixtures/claude-triage.jsonl");

    fn parsed(value: Value) -> Line {
        parse(value.to_string().as_bytes())
    }

    fn result(fields: Value) -> Result<Option<Outcome>, String> {
        let mut line = json!({"type": "result", "subtype": "success", "is_error": false,
            "structured_output": {"status": "done", "summary": "Tagged."}});
        line.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        match parsed(line) {
            Line::Result(result) => result,
            other => panic!("not a result: {other:?}"),
        }
    }

    #[test]
    fn a_recorded_run_yields_its_calls_answers_and_outcome_in_order() {
        assert_eq!(
            seen(RECORDED),
            [
                "loaded mattpocock-skills:triage, mattpocock-skills:implement, simplify, code-review",
                "user message",
                "call Read",
                "result, error false",
                "call Bash",
                "result, error true",
                "call AskUserQuestion",
                "asks Farewell",
                "result, error true",
                "call StructuredOutput",
                "result, error false",
                "Blocked",
            ]
        );
    }

    #[test]
    fn token_level_text_is_forwarded_and_other_deltas_are_not() {
        let delta = |delta: Value| {
            parsed(json!({"type": "stream_event",
                "event": {"type": "content_block_delta", "index": 1, "delta": delta}}))
        };
        assert_eq!(
            delta(json!({"type": "text_delta", "text": "Hel"})),
            Line::Events(vec![Event::Text { text: "Hel".into() }])
        );
        assert_eq!(
            delta(json!({"type": "input_json_delta", "partial_json": "{"})),
            Line::Events(vec![])
        );
    }

    #[test]
    fn thinking_is_shown_only_when_it_has_text() {
        let block = |thinking: &str| {
            parsed(json!({"type": "assistant", "message": {"content": [
                {"type": "thinking", "thinking": thinking, "signature": "x"}]}}))
        };
        assert_eq!(
            block("Is it a bug?"),
            Line::Events(vec![Event::Thinking {
                text: "Is it a bug?".into()
            }])
        );
        assert_eq!(block(""), Line::Events(vec![]));
    }

    // The events of a command that priority now moved to the background, as CLI 2.1.357 sent them.
    #[test]
    fn a_command_that_moves_to_the_background_is_told_from_one_that_starts_or_ends() {
        let updated = |patch: Value| {
            parsed(
                json!({"type": "system", "subtype": "task_updated", "task_id": "b1",
                "run_id": "r1", "patch": patch}),
            )
        };
        let listed = |tasks: Value| {
            parsed(json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks}))
        };
        let started = json!({"type": "system", "subtype": "task_started", "task_id": "b1",
            "run_id": "r1", "is_backgrounded": false, "task_type": "local_bash"});
        assert_eq!(parsed(started), Line::Events(vec![]));
        assert_eq!(
            listed(json!([{"task_id": "b1", "run_id": "r1", "task_type": "local_bash"}])),
            Line::BackgroundTasks(["b1".into()].into())
        );
        assert_eq!(
            updated(json!({"is_backgrounded": true})),
            Line::MovedToBackground("b1".into())
        );
        assert_eq!(
            updated(json!({"status": "completed"})),
            Line::Events(vec![])
        );
        assert_eq!(listed(json!([])), Line::BackgroundTasks([].into()));
    }

    #[test]
    fn unknown_types_and_broken_lines_are_ignored() {
        assert_eq!(
            parsed(json!({"type": "brand_new", "x": 1})),
            Line::Events(vec![])
        );
        assert_eq!(parse(b"not json"), Line::Events(vec![]));
        assert_eq!(parse(b""), Line::Events(vec![]));
    }

    #[test]
    fn half_an_emoji_is_replaced_and_the_rest_of_its_line_is_kept() {
        for (written, read) in [
            (r"cut \ud83c", "cut \u{fffd}"),
            (r"\uDF3B cut", "\u{fffd} cut"),
            (r"\ud83c\ud83c\udf3b\udf3b", "\u{fffd}🌻\u{fffd}"),
            (r"\ud83c\n\u0041", "\u{fffd}\nA"),
            (r"\\ud83c \\\ud83c", "\\ud83c \\\u{fffd}"),
        ] {
            let line = format!(r#"{{"type":"user","message":{{"content":"{written}"}}}}"#);
            let (role, text) = ("user".into(), read.into());
            let message = Event::Message { role, text };
            assert_eq!(parse(line.as_bytes()), Line::Events(vec![message]));
        }
    }

    #[test]
    fn an_error_result_or_an_invalid_outcome_is_a_failure() {
        assert_eq!(result(json!({})).unwrap().unwrap().summary, "Tagged.");
        assert_eq!(result(json!({"structured_output": null})), Ok(None));
        for (fields, reason) in [
            (json!({"is_error": true, "result": "API down"}), "API down"),
            (
                json!({"subtype": "error_during_execution"}),
                "error_during_execution",
            ),
            (json!({"structured_output": {"status": "done"}}), "invalid"),
            (
                json!({"structured_output": {"status": "great", "summary": "x"}}),
                "invalid",
            ),
        ] {
            let error = result(fields).unwrap_err();
            assert!(error.contains(reason), "{error}");
        }
    }
}
