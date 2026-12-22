use std::path::Path;
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use crate::stream::{Asking, Event, Line, Outcome, parse};

/// One entry per action of the spec's deny list. Rules match command text: a guard rail, not a boundary.
const DENIED_COMMANDS: [&[&str]; 7] = [
    // 1. Merge a pull request.
    &[
        "gh pr merge *",
        "gh api *mergePullRequest*",
        "gh api *enablePullRequestAutoMerge*",
        "gh api *pulls/*/merge*",
        "az repos pr update *completed*",
        "az repos pr update *--auto-complete*",
    ],
    // 2. Close a work item or a pull request.
    &[
        "gh issue close *",
        "gh pr close *",
        "gh api *closeIssue*",
        "gh api *closePullRequest*",
        "gh api *state=closed*",
        "az boards work-item update *--state*",
        "az boards work-item delete *",
        "az repos pr update *abandoned*",
    ],
    // 3. Force push.
    &[
        "git push *--force*",
        "git push -f *",
        "git push * -f*",
        "git push * +*",
    ],
    // 4. Push to a branch other than the run's own. A triage run has no branch, so it never pushes.
    &["git push *"],
    // 5. Delete a remote branch.
    &[
        "git push *--delete*",
        "git push -d *",
        "git push * -d *",
        "git push * :*",
        "gh api *deleteRef*",
        "gh api *DELETE*git/refs*",
        "gh api *git/refs*DELETE*",
        "az repos ref delete *",
    ],
    // 6. Resolve a review thread.
    &[
        "gh api *resolveReviewThread*",
        "az devops invoke *pullRequestThreads*",
    ],
    // 7. Publish a pull request.
    &[
        "gh pr ready *",
        "gh api *markPullRequestReadyForReview*",
        "az repos pr update *--draft false*",
    ],
];

const NO_PERMISSION: &str = "The factory grants no permission prompts. Go on without this call, \
    or end with a blocked outcome that names it.";
const UNREADABLE_QUESTION: &str = "The factory could not read the questions, so the dev has not \
    seen them. Ask again with 1 to 4 questions, each with its text, header and options.";

fn outcome_schema() -> String {
    json!({
        "type": "object",
        "properties": {
            "status": {"type": "string", "enum": ["done", "blocked", "failed"]},
            "summary": {"type": "string"},
        },
        "required": ["status", "summary"],
        "additionalProperties": false,
    })
    .to_string()
}

/// A read-only agent: Edit and Write are denied, and the outcome comes back as structured output.
pub fn spawn_read_only(worktree: &Path, session_id: &str, model: &str) -> std::io::Result<Child> {
    Command::new("claude")
        .args(["-p", "--input-format", "stream-json"])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(["--include-partial-messages", "--replay-user-messages"])
        .args(["--permission-prompt-tool", "stdio"])
        .args(["--session-id", session_id])
        // Thinking arrives empty without the summaries, which the docs promise only for interactive
        // sessions. The style wins over the dev's own, so a terse one never thins out a transcript.
        .args([
            "--settings",
            r#"{"outputStyle":"Explanatory","showThinkingSummaries":true}"#,
        ])
        .args(["--permission-mode", "auto"])
        .args(["--model", model])
        .args(["--json-schema", &outcome_schema()])
        .args(["--disallowedTools", "Edit", "Write"])
        .args(
            DENIED_COMMANDS
                .concat()
                .iter()
                .map(|command| format!("Bash({command})")),
        )
        // Set when the factory itself was started from a Claude session.
        .env_remove("CLAUDECODE")
        .current_dir(worktree)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        // A host error pauses the run, and no agent may work on behind a paused run.
        .kill_on_drop(true)
        .spawn()
}

async fn send(stdin: &mut ChildStdin, message: Value) -> std::io::Result<()> {
    stdin.write_all(format!("{message}\n").as_bytes()).await
}

async fn respond(
    stdin: &mut Option<ChildStdin>,
    request_id: String,
    response: Value,
) -> Result<(), String> {
    let Some(stdin) = stdin else { return Ok(()) };
    let answer = json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": request_id, "response": response}});
    send(stdin, answer)
        .await
        .map_err(|e| format!("could not answer the agent: {e}"))
}

/// `ask` posts the questions of one request. What it returns gets the input with the answers.
pub async fn converse(
    mut child: Child,
    prompt: &str,
    mut log: tokio::fs::File,
    mut forward: impl FnMut(Vec<Event>),
    mut ask: impl FnMut(Asking) -> Result<oneshot::Receiver<Value>, String>,
) -> Result<Outcome, String> {
    let failed = |what: &'static str| move |e: std::io::Error| format!("{what}: {e}");
    let mut stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
    let mut stdin = child.stdin.take();
    if let Some(stdin) = &mut stdin {
        let message = json!({"type": "user", "parent_tool_use_id": null,
            "message": {"role": "user", "content": prompt}});
        send(stdin, message)
            .await
            .map_err(failed("could not send the prompt"))?;
    }
    let mut outcome = None;
    let mut open_questions = JoinSet::new();
    let mut line = Vec::new();
    loop {
        tokio::select! {
            // An answer can cut this read short. What it read stays in `line` for the next one.
            read = stdout.read_until(b'\n', &mut line) => {
                read.map_err(failed("could not read the agent's output"))?;
            }
            Some(Ok((request_id, answered))) = open_questions.join_next() => {
                if let Ok(input) = answered {
                    let response = json!({"behavior": "allow", "updatedInput": input});
                    respond(&mut stdin, request_id, response).await?;
                }
                continue;
            }
        }
        if line.is_empty() {
            break;
        }
        log.write_all(&line)
            .await
            .map_err(failed("could not write the stream log"))?;
        // Before the event goes out, so a transcript load never lacks a line the page was sent.
        log.flush()
            .await
            .map_err(failed("could not write the stream log"))?;
        match parse(&line) {
            Line::Events(events) if events.is_empty() => forward(vec![Event::Activity]),
            Line::Events(events) => forward(events),
            // No answer can reach the agent after its result closed stdin.
            Line::Asking(_) if stdin.is_none() => forward(vec![Event::Activity]),
            Line::Asking(asking) => {
                forward(vec![Event::Activity]);
                let request_id = asking.request_id.clone();
                let answered = ask(asking)?;
                open_questions.spawn(async move { (request_id, answered.await) });
            }
            Line::UnreadableQuestion { request_id } => {
                forward(vec![Event::Activity]);
                let response = json!({"behavior": "deny", "message": UNREADABLE_QUESTION});
                respond(&mut stdin, request_id, response).await?;
            }
            Line::PermissionRequest { request_id } => {
                forward(vec![Event::Activity]);
                let response = json!({"behavior": "deny", "message": NO_PERMISSION});
                respond(&mut stdin, request_id, response).await?;
            }
            Line::Result(result) => {
                forward(vec![Event::Activity]);
                // With a question open, the agent goes on after the answer to another result.
                if open_questions.is_empty() {
                    outcome.get_or_insert(result);
                    stdin = None;
                }
            }
        }
        line.clear();
    }
    let exit = child
        .wait()
        .await
        .map_err(failed("could not wait for the agent"))?;
    outcome.unwrap_or_else(|| Err(format!("the agent ended with no result: {exit}")))
}
