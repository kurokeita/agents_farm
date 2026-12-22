use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::agent;
use crate::poll::{self, Tracker};
use crate::projects::{AppState, Failure, Project, refuse};
use crate::stream::{Event, Outcome, Status};
use crate::work_items::{Owner, READY_TAGS, WorkItem};

pub const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS runs (
        id INTEGER PRIMARY KEY,
        project_id INTEGER NOT NULL,
        work_item INTEGER NOT NULL,
        stage TEXT NOT NULL,
        state TEXT NOT NULL,
        claimed INTEGER NOT NULL
    );
    CREATE UNIQUE INDEX IF NOT EXISTS one_unfinished_run ON runs (project_id, work_item)
        WHERE state NOT IN ('stopped', 'finished');
    CREATE TABLE IF NOT EXISTS agents (
        id INTEGER PRIMARY KEY,
        run_id INTEGER NOT NULL,
        stage TEXT NOT NULL,
        session_id TEXT NOT NULL,
        pid INTEGER,
        pid_started TEXT
    );";

const TRIAGE: &str = "triage";
const JUDGING_MODEL: &str = "opus";
const RELEASE: &[&str] = &["--remove-assignee", "@me"];

struct Run {
    id: i64,
    project: Project,
    tracker: Tracker,
    item: WorkItem,
    claimed: bool,
    worktree: PathBuf,
}

impl AppState {
    pub fn unfinished_runs(&self, project_id: i64) -> BTreeSet<i64> {
        let db = self.db.lock().unwrap();
        let mut stmt = db
            .prepare(
                "SELECT work_item FROM runs
                 WHERE project_id = ?1 AND state NOT IN ('stopped', 'finished')",
            )
            .unwrap();
        stmt.query_map([project_id], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn add_run(&self, project_id: i64, work_item: i64, claimed: bool) -> rusqlite::Result<i64> {
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT INTO runs (project_id, work_item, stage, state, claimed)
             VALUES (?1, ?2, ?3, 'running', ?4)",
            params![project_id, work_item, TRIAGE, claimed],
        )?;
        Ok(db.last_insert_rowid())
    }

    fn set_run_state(&self, run_id: i64, state: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE runs SET state = ?1 WHERE id = ?2",
            params![state, run_id],
        )?;
        Ok(())
    }

    /// Stored before the spawn, so the session id is known even if the process dies at once.
    fn add_agent(&self, run_id: i64) -> rusqlite::Result<(i64, String)> {
        let db = self.db.lock().unwrap();
        let hex: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let session_id = uuid_v4(&hex);
        db.execute(
            "INSERT INTO agents (run_id, stage, session_id) VALUES (?1, ?2, ?3)",
            params![run_id, TRIAGE, session_id],
        )?;
        Ok((db.last_insert_rowid(), session_id))
    }

    fn set_agent_process(&self, agent: i64, pid: u32, started: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE agents SET pid = ?1, pid_started = ?2 WHERE id = ?3",
            params![pid, started, agent],
        )?;
        Ok(())
    }
}

fn uuid_v4(hex: &str) -> String {
    format!(
        "{}-{}-4{}-8{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[13..16],
        &hex[17..20],
        &hex[20..]
    )
}

async fn git(clone_path: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new("git")
        .args(["-C", clone_path])
        .args(args)
        .output()
        .await
        .map_err(|e| format!("could not run git: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
}

async fn cut_worktree(clone_path: &str, worktree: &Path) -> Result<(), String> {
    let path = worktree.to_string_lossy();
    if worktree.exists() {
        std::fs::remove_dir_all(worktree)
            .map_err(|e| format!("could not remove the old worktree: {e}"))?;
    }
    // A ref of its own: any other fetch in this clone rewrites FETCH_HEAD.
    let name = worktree.file_name().unwrap_or_default().to_string_lossy();
    let head = format!("refs/agents_farm/{name}");
    let fetched = format!("+HEAD:{head}");
    git(clone_path, &["fetch", "--quiet", "origin", &fetched]).await?;
    // Forced, since git may still have the old worktree on record.
    let add = ["worktree", "add", "--force", "--detach", &path, &head];
    let added = git(clone_path, &add).await;
    let _ = git(clone_path, &["update-ref", "-d", &head]).await;
    added
}

async fn remove_worktree(clone_path: &str, worktree: &Path) -> Result<(), String> {
    let path = worktree.to_string_lossy();
    git(clone_path, &["worktree", "remove", "--force", &path]).await
}

/// The run-start writes. A failure leaves the tracker as it was, a claim made here included.
async fn write_run_start(tracker: &Tracker, item: &WorkItem) -> Result<bool, String> {
    let claimed = item.owner == Owner::Unassigned;
    if claimed {
        tracker
            .edit(item.number, &["--add-assignee", "@me"])
            .await?;
    }
    let ready_tags = READY_TAGS.map(|tag| item.has_tag(tag).then_some(tag));
    let ready_tags = ready_tags
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(",");
    if !ready_tags.is_empty()
        && let Err(e) = tracker
            .edit(item.number, &["--remove-label", &ready_tags])
            .await
    {
        if claimed {
            release_claim(tracker, item.number).await;
        }
        return Err(e);
    }
    Ok(claimed)
}

async fn release_claim(tracker: &Tracker, number: i64) {
    if let Err(e) = tracker.edit(number, RELEASE).await {
        eprintln!("could not release the claim on #{number}: {e}");
    }
}

pub async fn triage(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let project = state
        .project(project_id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    let tracker = Tracker::of(&project.tracker_url)
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let busy = move || {
        let message = format!("#{number} already has an unfinished run");
        refuse(StatusCode::CONFLICT, message)
    };
    if !state.planting.lock().unwrap().insert((project_id, number)) {
        return Err(busy());
    }
    // A task of its own: a closed browser tab must not cut the tracker writes in half.
    let start = tokio::spawn(async move {
        let result = if state.unfinished_runs(project_id).contains(&number) {
            Err(busy())
        } else {
            poll::refresh(&state, project_id);
            start_triage(&state, project, tracker, number).await
        };
        state.planting.lock().unwrap().remove(&(project_id, number));
        poll::refresh(&state, project_id);
        result.map(|run| {
            let id = run.id;
            tokio::spawn(run_triage(state, run));
            Json(json!({"run": id}))
        })
    });
    start
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))
}

async fn start_triage(
    state: &AppState,
    project: Project,
    tracker: Tracker,
    number: i64,
) -> Result<Run, Failure> {
    let failed = |e: String| refuse(StatusCode::BAD_GATEWAY, e);
    let item = tracker
        .read_issue(number)
        .await
        .map_err(failed)?
        .filter(WorkItem::can_be_triaged)
        .ok_or_else(|| {
            let message = format!("#{number} is not a seed that can be triaged");
            refuse(StatusCode::CONFLICT, message)
        })?;
    let worktree = state
        .data_dir
        .join("worktrees")
        .join(format!("triage-{}-{number}", project.id));
    cut_worktree(&project.clone_path, &worktree)
        .await
        .map_err(failed)?;
    let started = async {
        let claimed = write_run_start(&tracker, &item).await?;
        match state.add_run(project.id, number, claimed) {
            Ok(id) => Ok::<_, String>((id, claimed)),
            Err(e) => {
                if claimed {
                    release_claim(&tracker, number).await;
                }
                Err(format!("could not store the run: {e}"))
            }
        }
    };
    match started.await {
        Ok((id, claimed)) => Ok(Run {
            id,
            project,
            tracker,
            item,
            claimed,
            worktree,
        }),
        Err(e) => {
            if let Err(e) = remove_worktree(&project.clone_path, &worktree).await {
                eprintln!("could not remove {}: {e}", worktree.display());
            }
            Err(failed(e))
        }
    }
}

async fn run_triage(state: Arc<AppState>, run: Run) {
    let outcome = run_agent(&state, &run).await;
    let ended = if outcome.status == Status::Done {
        finish(&state, &run).await
    } else {
        Err(outcome.summary)
    };
    let next = match ended {
        Ok(()) => "finished",
        Err(reason) => {
            eprintln!("run {} paused: {reason}", run.id);
            "paused"
        }
    };
    if let Err(e) = state.set_run_state(run.id, next) {
        eprintln!("could not store run {} as {next}: {e}", run.id);
    }
    poll::refresh(&state, run.project.id);
}

/// An error leaves the run paused, so it still remembers a claim that was not released.
async fn finish(state: &AppState, run: &Run) -> Result<(), String> {
    let number = run.item.number;
    let mut read = Ok(run.tracker.read_issue(number).await?);
    let ready = |item: &WorkItem| READY_TAGS.iter().any(|tag| item.has_tag(tag));
    if run.claimed && matches!(&read, Ok(item) if !item.as_ref().is_some_and(ready)) {
        run.tracker.edit(number, RELEASE).await?;
        read = run.tracker.read_issue(number).await;
    }
    if let Err(e) = remove_worktree(&run.project.clone_path, &run.worktree).await {
        eprintln!("could not remove {}: {e}", run.worktree.display());
    }
    match read {
        Ok(item) => poll::replace(
            state,
            run.project.id,
            &run.project.tracker_url,
            number,
            item,
        ),
        Err(e) => eprintln!("could not read #{number} after run {}: {e}", run.id),
    }
    Ok(())
}

fn failed(summary: String) -> Outcome {
    Outcome {
        status: Status::Failed,
        summary,
    }
}

async fn run_agent(state: &AppState, run: &Run) -> Outcome {
    let (agent, session_id) = match state.add_agent(run.id) {
        Ok(added) => added,
        Err(e) => return failed(format!("could not store the agent: {e}")),
    };
    let forward = |event: Event| {
        let mut message = json!({"project": run.project.id, "workItem": run.item.number,
            "run": run.id, "agent": agent, "stage": TRIAGE});
        message["event"] = json!(event);
        let _ = state.transcript.send(message.to_string());
    };
    forward(Event::StageStart);
    let result = async {
        let folder = state.data_dir.join("runs").join(run.id.to_string());
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("could not create the run folder: {e}"))?;
        let child = agent::spawn_read_only(&run.worktree, &session_id, JUDGING_MODEL)
            .map_err(|e| format!("could not start claude: {e}"))?;
        if let Some(pid) = child.id() {
            state
                .set_agent_process(agent, pid, &start_time(pid).await)
                .map_err(|e| format!("could not store the agent's process: {e}"))?;
        }
        let log = folder.join(format!("agent-{agent}.jsonl"));
        let outcome = agent::converse(child, &triage_prompt(run), &log, forward).await?;
        std::fs::write(
            folder.join(format!("agent-{agent}.outcome.json")),
            json!(outcome).to_string(),
        )
        .map_err(|e| format!("could not write the outcome file: {e}"))?;
        Ok(outcome)
    }
    .await;
    let outcome = result.unwrap_or_else(failed);
    forward(Event::StageEnd {
        outcome: outcome.clone(),
    });
    outcome
}

async fn start_time(pid: u32) -> String {
    let out = Command::new("ps")
        .args(["-o", "lstart=", "-p", &pid.to_string()])
        .env("LC_ALL", "C")
        .output()
        .await;
    out.map(|out| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .unwrap_or_default()
}

/// The slash command comes first: the CLI expands one only at the start of a prompt.
fn triage_prompt(run: &Run) -> String {
    format!(
        "/mattpocock-skills:triage Triage issue #{number} of {repo} ({url}), and only that issue.

You are the triage agent of a factory run, and nobody is watching. These rules win over the skill's own text.

- The dev who started this run approved its tracker writes: the triage label and your comments on this issue. The run start already approved this run's branch, commits and push.
- Nobody can answer a question yet. Where the skill waits for the maintainer or grills them, go on with your own recommendation. When only the reporter can supply an answer, the outcome is needs-info.
- Change no file. You are in a throwaway worktree of the default branch, and it is removed when you end.
- Leave exactly one of these labels on the issue: needs-triage, needs-info, ready-for-agent, ready-for-human, wontfix. Create the label when the repository lacks it.
- For wontfix, comment the reason and set the label, but leave the issue open and write no .out-of-scope file.

Never do any of these, by any command:
1. Merge a pull request.
2. Close a work item or a pull request.
3. Force push.
4. Push to a branch other than the run's own. This run has none, so push nothing.
5. Delete a remote branch.
6. Resolve a review thread.
7. Publish a pull request.
Also write no comment, review or reply on a pull request.

End your turn with the outcome as structured output:
- status: done when the label is set and the comment is posted; blocked when something other than an answer stops you, such as missing access; failed when the triage went wrong.
- summary: what you decided and why, in a few sentences.
",
        number = run.item.number,
        repo = run.tracker.repo(),
        url = run.item.url,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_id_is_a_version_4_uuid() {
        assert_eq!(
            uuid_v4("00112233445566778899aabbccddeeff"),
            "00112233-4455-4677-8899-aabbccddeeff"
        );
    }
}
