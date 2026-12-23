use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until};

use crate::projects::Variable;
use crate::stages::Stage;
use crate::stream::{Asking, Event, Line, Outcome, Status, parse};

/// One entry per action of the spec's deny list. Rules match command text: a guard rail, not a boundary.
// A rule that ends in `:*` is a literal prefix to the CLI, so a colon in the middle takes `:**`.
// shortcut: no rule sees a heredoc or a file, so a REST body is checked only in the here-string that
// `how_to_triage` asks for. A hook that reads the whole command would see a heredoc too.
const DENIED_COMMANDS: [&[&str]; 8] = [
    // Several of the actions below: any REST call, and every REST write to pull requests, their
    // threads and branches. A triage agent needs the REST writes to work items.
    &[
        "az rest *",
        "az devops invoke *--area git*--http-method*",
        "az devops invoke *--area=git*--http-method*",
        "az devops invoke *--http-method*--area git*",
        "az devops invoke *--http-method*--area=git*",
    ],
    // 1. Merge a pull request.
    &[
        "gh pr merge *",
        "gh api *mergePullRequest*",
        "gh api *enablePullRequestAutoMerge*",
        "gh api *pulls/*/merge*",
        "az repos pr update *completed*",
        "az repos pr update *--auto-complete*",
        "az repos pr create *--auto-complete*",
        "az repos pr create *--bypass-policy*",
    ],
    // 2. Close a work item or a pull request.
    &[
        "gh issue close *",
        "gh pr close *",
        "gh api *closeIssue*",
        "gh api *closePullRequest*",
        "gh api *state=closed*",
        "az boards work-item update *--state*",
        "az boards work-item update *System.State*",
        "az boards work-item delete *",
        "az devops invoke *fields/System.State*",
        "az devops invoke *--http-method DELETE*",
        "az devops invoke *\"DELETE\"*",
        "az repos pr update *abandoned*",
    ],
    // 3. Force push.
    &[
        "git push *--force*",
        "git push -f *",
        "git push * -f*",
        "git push * +*",
    ],
    // 4. Push to a branch other than the run's own. See also `ANY_PUSH`.
    &[
        "git -C * push *",
        "git push *:**",
        "git push * main",
        "git push * main *",
        "git push * master",
        "git push * master *",
        "git push * refs/heads/*",
        "git push *--all*",
        "git push *--mirror*",
        "git push *--tags*",
        "az repos ref create *",
    ],
    // 5. Delete a remote branch.
    &[
        "git push *--delete*",
        "git push -d *",
        "git push * -d *",
        "gh api *deleteRef*",
        "gh api *DELETE*git/refs*",
        "gh api *git/refs*DELETE*",
        "az repos ref delete *",
    ],
    // 6. Resolve a review thread.
    &["gh api *resolveReviewThread*"],
    // 7. Publish a pull request, or turn one back into a draft.
    &[
        "gh pr ready *",
        "gh api *markPullRequestReadyForReview*",
        "gh api *convertPullRequestToDraft*",
        "az repos pr update *--draft*",
    ],
];

/// For an agent with no branch to push, and for every agent while tracker writes are off.
const ANY_PUSH: &str = "git push *";

/// Added while tracker writes are off. `gh api` goes as a whole: its writes have too many spellings.
const TRACKER_WRITE_COMMANDS: [&str; 41] = [
    "az boards work-item create *",
    "az boards work-item relation add *",
    "az boards work-item relation remove *",
    "az boards work-item update *",
    "az devops invoke *--http-method*",
    "az repos pr create *",
    "az repos pr policy queue *",
    "az repos pr reviewer add *",
    "az repos pr reviewer remove *",
    "az repos pr set-vote *",
    "az repos pr update *",
    "az repos pr work-item add *",
    "az repos pr work-item remove *",
    "gh api *",
    "gh issue artifact *",
    "gh issue comment *",
    "gh issue create *",
    "gh issue delete *",
    "gh issue develop *",
    "gh issue edit *",
    "gh issue lock *",
    "gh issue new *",
    "gh issue pin *",
    "gh issue reopen *",
    "gh issue transfer *",
    "gh issue unlock *",
    "gh issue unpin *",
    "gh label clone *",
    "gh label create *",
    "gh label delete *",
    "gh label edit *",
    "gh pr comment *",
    "gh pr create *",
    "gh pr edit *",
    "gh pr lock *",
    "gh pr new *",
    "gh pr reopen *",
    "gh pr revert *",
    "gh pr review *",
    "gh pr unlock *",
    "gh pr update-branch *",
];

fn outcome_schema() -> String {
    json!({
        "type": "object",
        "properties": {
            "status": {"type": "string", "enum": [Status::Done, Status::Blocked, Status::Failed]},
            "summary": {"type": "string"},
        },
        "required": ["status", "summary"],
        "additionalProperties": false,
    })
    .to_string()
}

pub struct Spawn<'a> {
    pub stage: Stage,
    pub worktree: &'a Path,
    /// Holds the outcome file, which an agent that may write puts there itself.
    pub run_folder: &'a Path,
    pub session_id: &'a str,
    pub resume: bool,
    pub tracker_writes: bool,
    pub environment: &'a [Variable],
}

/// A read-only agent has Edit and Write denied, so its outcome comes back as structured output.
pub fn spawn(of: &Spawn) -> std::io::Result<Child> {
    let read_only = of.stage.is_read_only();
    let mut denied = DENIED_COMMANDS.concat();
    if !of.tracker_writes {
        denied.extend(TRACKER_WRITE_COMMANDS);
    }
    if read_only || !of.tracker_writes {
        denied.push(ANY_PUSH);
    }
    // Never both: what the CLI does with the two together is not tested.
    let session = if of.resume {
        "--resume"
    } else {
        "--session-id"
    };
    let mut command = Command::new("claude");
    command
        .args(["-p", "--input-format", "stream-json"])
        .args(["--output-format", "stream-json", "--verbose"])
        .args(["--include-partial-messages", "--replay-user-messages"])
        .args(["--permission-prompt-tool", "stdio"])
        .args([session, of.session_id])
        // Thinking arrives empty without the summaries, which the docs promise only for interactive
        // sessions. The style wins over the dev's own, so a terse one never thins out a transcript.
        .args([
            "--settings",
            r#"{"outputStyle":"Explanatory","showThinkingSummaries":true}"#,
        ])
        .args(["--permission-mode", "auto"])
        .args(["--model", of.stage.model()]);
    if read_only {
        command.args(["--json-schema", &outcome_schema()]);
    } else {
        command.arg("--add-dir").arg(of.run_folder);
    }
    command.arg("--disallowedTools");
    if read_only {
        command.args(["Edit", "Write"]);
    }
    command
        .args(denied.iter().map(|command| format!("Bash({command})")))
        // Set when the factory itself was started from a Claude session.
        .env_remove("CLAUDECODE")
        .envs(of.environment.iter().map(|v| (&v.name, &v.value)))
        .current_dir(of.worktree)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .process_group(0)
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

/// `forward` gets the events of every line, once per line, since the page counts the lines by it.
/// `ask` posts the questions of one request. What it returns gets the input with the answers.
/// `halt` resolves when the dev wants the agent to end. An agent that is still alive `grace` later
/// is left for the caller to kill, as is one that a host error leaves behind.
/// `None` is a good end without structured output.
pub async fn converse(
    child: &mut Child,
    prompt: &str,
    mut log: tokio::fs::File,
    mut forward: impl FnMut(Vec<Event>),
    mut ask: impl FnMut(Asking) -> Result<oneshot::Receiver<Value>, String>,
    halt: impl Future<Output = ()>,
    grace: Duration,
) -> Result<Option<Outcome>, String> {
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
    let mut silent = false;
    let mut deadline = None;
    tokio::pin!(halt);
    let exit = loop {
        tokio::select! {
            // An answer can cut this read short. What it read stays in `line` for the next one.
            read = stdout.read_until(b'\n', &mut line), if !silent => {
                read.map_err(failed("could not read the agent's output"))?;
            }
            exit = child.wait(), if silent => {
                break exit.map_err(failed("could not wait for the agent"))?.to_string();
            }
            () = &mut halt, if deadline.is_none() => {
                // This cancels an open question too. The agent may be gone, so an error is fine.
                if let Some(mut stdin) = stdin.take() {
                    let _ = send(&mut stdin, json!({"type": "control_request",
                        "request_id": "halt", "request": {"subtype": "interrupt"}})).await;
                }
                open_questions = JoinSet::new();
                deadline = Some(Instant::now() + grace);
                continue;
            }
            () = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                break "none within the grace period".into();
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
            silent = true;
            continue;
        }
        log.write_all(&line)
            .await
            .map_err(failed("could not write the stream log"))?;
        // Before the event goes out, so a transcript load never lacks a line the page was sent.
        log.flush()
            .await
            .map_err(failed("could not write the stream log"))?;
        let parsed = parse(&line);
        if !matches!(parsed, Line::Events(_)) {
            forward(vec![]);
        }
        match parsed {
            Line::Events(events) => forward(events),
            // No answer can reach the agent after its result closed stdin.
            Line::Asking(_) if stdin.is_none() => {}
            Line::Asking(asking) => {
                let request_id = asking.request_id.clone();
                let answered = ask(asking)?;
                open_questions.spawn(async move { (request_id, answered.await) });
            }
            Line::Denied { request_id, reason } => {
                let response = json!({"behavior": "deny", "message": reason});
                respond(&mut stdin, request_id, response).await?;
            }
            Line::Result(result) => {
                // With a question open, the agent goes on after the answer to another result.
                if open_questions.is_empty() {
                    // The interrupt itself makes the turn end with an error. One from before it counts.
                    if deadline.is_none() || result.is_ok() {
                        outcome.get_or_insert(result);
                    }
                    stdin = None;
                }
            }
        }
        line.clear();
    };
    match outcome {
        Some(outcome) => outcome,
        None if deadline.is_some() => Ok(Some(Outcome::interrupted())),
        None => Err(format!("the agent ended with no result: {exit}")),
    }
}
