use std::path::Path;
use std::process::Stdio;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};

use crate::stream::{Event, Line, Outcome, parse};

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

const NO_ANSWER: &str = "Nobody can answer questions in this run yet. Go on with your own \
    recommendation. If only the reporter can supply the answer, end the triage as needs-info.";
const NO_PERMISSION: &str = "The factory grants no permission prompts. Go on without this call, \
    or end with a blocked outcome that names it.";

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

pub async fn converse(
    mut child: Child,
    prompt: &str,
    mut log: tokio::fs::File,
    mut forward: impl FnMut(Vec<Event>),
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
    let mut line = Vec::new();
    while stdout
        .read_until(b'\n', &mut line)
        .await
        .map_err(failed("could not read the agent's output"))?
        > 0
    {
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
            Line::PermissionRequest { request_id, tool } => {
                forward(vec![Event::Activity]);
                let reason = if tool == "AskUserQuestion" {
                    NO_ANSWER
                } else {
                    NO_PERMISSION
                };
                let answer = json!({"type": "control_response", "response": {
                    "subtype": "success", "request_id": request_id,
                    "response": {"behavior": "deny", "message": reason}}});
                if let Some(stdin) = &mut stdin {
                    send(stdin, answer)
                        .await
                        .map_err(failed("could not answer the agent"))?;
                }
            }
            // The host answers each request at once and sends nothing else, so no question is
            // pending and nothing is unread here: the first result ends the stage.
            Line::Result(result) => {
                forward(vec![Event::Activity]);
                outcome.get_or_insert(result);
                stdin = None;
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
