use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::process::Command;

use crate::agent;
use crate::inbox::Asker;
use crate::poll::{self, Tracker};
use crate::projects::{AppState, FARMHAND_LIMIT, Failure, Project, refuse};
use crate::stream::{Event, Outcome, Status};
use crate::transcript::AgentFiles;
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
        pid_started TEXT,
        farmhand INTEGER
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
    agent: i64,
    session_id: String,
    farmhand: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BusyFarmhand {
    farmhand: i64,
    project: i64,
    work_item: i64,
    waiting_on_dev: bool,
    planted: bool,
}

/// A run as the detail pane lists it, with its latest agent.
#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ListedRun {
    id: i64,
    stage: String,
    state: String,
    agent: i64,
    last_event_at: Option<u64>,
}

fn next_farmhand(busy: &[BusyFarmhand], freed: &[i64]) -> Option<i64> {
    let last_freed_first = freed.iter().rev().copied();
    last_freed_first
        .chain(0..FARMHAND_LIMIT)
        .find(|number| busy.iter().all(|b| b.farmhand != *number))
}

impl AppState {
    pub fn busy_farmhands(&self) -> Vec<BusyFarmhand> {
        let planting = self.planting.lock().unwrap().clone();
        self.busy_with(&planting)
    }

    fn busy_with(&self, planting: &BTreeMap<(i64, i64), i64>) -> Vec<BusyFarmhand> {
        let db = self.db.lock().unwrap();
        let mut stmt = db
            .prepare(
                "SELECT a.farmhand, r.project_id, r.work_item, r.state = 'paused'
                    OR EXISTS (SELECT 1 FROM inbox i WHERE i.agent_id = a.id)
                 FROM agents a JOIN runs r ON r.id = a.run_id
                 WHERE r.state NOT IN ('stopped', 'finished') AND a.farmhand IS NOT NULL",
            )
            .unwrap();
        let mut busy: Vec<BusyFarmhand> = stmt
            .query_map([], |r| {
                Ok(BusyFarmhand {
                    farmhand: r.get(0)?,
                    project: r.get(1)?,
                    work_item: r.get(2)?,
                    waiting_on_dev: r.get(3)?,
                    planted: true,
                })
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for (&(project, work_item), &farmhand) in planting {
            if busy.iter().all(|b| b.farmhand != farmhand) {
                busy.push(BusyFarmhand {
                    farmhand,
                    project,
                    work_item,
                    waiting_on_dev: false,
                    planted: true,
                });
            }
        }
        busy
    }

    /// Marks the work item as planting. The run's first agent counts from here on.
    fn take_farmhand(&self, project_id: i64, number: i64) -> Result<i64, Failure> {
        let mut planting = self.planting.lock().unwrap();
        let busy = self.busy_with(&planting);
        if planting.contains_key(&(project_id, number))
            || self.unfinished_runs(project_id).contains(&number)
        {
            let message = format!("#{number} already has an unfinished run");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        let mut freed = self.freed_farmhands.lock().unwrap();
        let farmhand = next_farmhand(&busy, &freed).ok_or_else(|| {
            let message = format!("all {FARMHAND_LIMIT} farmhands are busy");
            refuse(StatusCode::CONFLICT, message)
        })?;
        freed.retain(|f| *f != farmhand);
        planting.insert((project_id, number), farmhand);
        Ok(farmhand)
    }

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

    /// Every run of the project by work item number, the newest first.
    pub fn listed_runs(&self, project_id: i64) -> BTreeMap<i64, Vec<ListedRun>> {
        let db = self.db.lock().unwrap();
        let mut stmt = db
            .prepare(
                "SELECT r.work_item, r.id, r.stage, r.state, MAX(a.id)
                 FROM runs r JOIN agents a ON a.run_id = r.id
                 WHERE r.project_id = ?1 GROUP BY r.id ORDER BY r.id DESC",
            )
            .unwrap();
        let rows = stmt
            .query_map([project_id], |r| {
                let (id, agent) = (r.get(1)?, r.get(4)?);
                let run = ListedRun {
                    id,
                    stage: r.get(2)?,
                    state: r.get(3)?,
                    agent,
                    last_event_at: AgentFiles::of(self, id, agent).last_event_at().ok(),
                };
                Ok((r.get(0)?, run))
            })
            .unwrap();
        let mut runs: BTreeMap<i64, Vec<ListedRun>> = BTreeMap::new();
        for row in rows {
            let (work_item, run) = row.unwrap();
            runs.entry(work_item).or_default().push(run);
        }
        runs
    }

    /// The agent's run, and whether its process was ever started.
    pub fn run_of(&self, agent: i64) -> Option<(i64, bool)> {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT run_id, pid IS NOT NULL FROM agents WHERE id = ?1",
            [agent],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok()
    }

    /// Stores the run with its first agent, before the spawn, so the session id is known even if
    /// the process dies at once. Returns both ids and the session id.
    fn add_run(
        &self,
        project_id: i64,
        work_item: i64,
        claimed: bool,
        farmhand: i64,
    ) -> rusqlite::Result<(i64, i64, String)> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO runs (project_id, work_item, stage, state, claimed)
             VALUES (?1, ?2, ?3, 'running', ?4)",
            params![project_id, work_item, TRIAGE, claimed],
        )?;
        let run = tx.last_insert_rowid();
        let hex: String = tx.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
        let session_id = uuid_v4(&hex);
        tx.execute(
            "INSERT INTO agents (run_id, stage, session_id, farmhand) VALUES (?1, ?2, ?3, ?4)",
            params![run, TRIAGE, session_id, farmhand],
        )?;
        let agent = tx.last_insert_rowid();
        tx.commit()?;
        Ok((run, agent, session_id))
    }

    fn set_run_state(&self, run_id: i64, state: &str) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE runs SET state = ?1 WHERE id = ?2",
            params![state, run_id],
        )?;
        Ok(())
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
    let farmhand = state.take_farmhand(project_id, number)?;
    // A task of its own: a closed browser tab must not cut the tracker writes in half.
    let start = tokio::spawn(async move {
        poll::refresh(&state, project_id);
        let result = start_triage(&state, project, tracker, number, farmhand).await;
        state.planting.lock().unwrap().remove(&(project_id, number));
        if result.is_err() {
            state.freed_farmhands.lock().unwrap().push(farmhand);
        }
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
    farmhand: i64,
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
        match state.add_run(project.id, number, claimed, farmhand) {
            Ok(added) => Ok::<_, String>((added, claimed)),
            Err(e) => {
                if claimed {
                    release_claim(&tracker, number).await;
                }
                Err(format!("could not store the run: {e}"))
            }
        }
    };
    match started.await {
        Ok(((id, agent, session_id), claimed)) => Ok(Run {
            id,
            project,
            tracker,
            item,
            claimed,
            worktree,
            agent,
            session_id,
            farmhand,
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
    if next == "finished" {
        state.freed_farmhands.lock().unwrap().push(run.farmhand);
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
    let agent = run.agent;
    let line = AtomicU64::new(0);
    // Every event names its line in the stream log. Stage boundaries take the places around it.
    let forward = |events: Vec<Event>| {
        let line = line.fetch_add(1, Ordering::Relaxed);
        for event in events {
            let message = json!({"project": run.project.id, "workItem": run.item.number,
                "run": run.id, "agent": agent, "stage": TRIAGE, "line": line, "event": event});
            let _ = state.transcript.send(message.to_string());
        }
    };
    forward(vec![Event::StageStart]);
    let files = AgentFiles::of(state, run.id, agent);
    let result = async {
        std::fs::create_dir_all(&files.folder)
            .map_err(|e| format!("could not create the run folder: {e}"))?;
        // Before the spawn, so a missing stream log means a deleted one.
        let log = tokio::fs::File::create(&files.log)
            .await
            .map_err(|e| format!("could not create the stream log: {e}"))?;
        let child = agent::spawn_read_only(&run.worktree, &run.session_id, JUDGING_MODEL)
            .map_err(|e| format!("could not start claude: {e}"))?;
        if let Some(pid) = child.id() {
            state
                .set_agent_process(agent, pid, &start_time(pid).await)
                .map_err(|e| format!("could not store the agent's process: {e}"))?;
        }
        let asker = Asker {
            project: run.project.id,
            work_item: run.item.number,
            run: run.id,
            stage: TRIAGE,
            agent,
        };
        let ask = |asking| {
            state
                .ask(&asker, asking)
                .map_err(|e| format!("could not store the question: {e}"))
        };
        agent::converse(child, &triage_prompt(run), log, &forward, ask).await
    }
    .await;
    if let Err(e) = state.close_questions(agent) {
        eprintln!("could not close the questions of agent {agent}: {e}");
    }
    let mut outcome = result.unwrap_or_else(failed);
    if let Err(e) = std::fs::write(&files.outcome, json!(outcome).to_string()) {
        outcome = failed(format!("could not write the outcome file: {e}"));
    }
    forward(vec![Event::StageEnd {
        outcome: outcome.clone(),
    }]);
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

You are the triage agent of a factory run. The dev reads and answers only what you ask with the AskUserQuestion tool. These rules win over the skill's own text.

- The dev who started this run approved its tracker writes: the triage label and your comments on this issue. The run start already approved this run's branch, commits and push.
- The dev is the maintainer. Where the skill waits for the maintainer or grills them, ask with AskUserQuestion, put your recommendation first, and wait for the answer, which can take hours. Never end your turn to ask. When only the reporter can supply an answer, the outcome is needs-info.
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
    fn the_farmhand_that_got_free_last_goes_first_and_the_limit_holds() {
        let busy = |numbers: std::ops::Range<i64>| -> Vec<_> {
            numbers
                .map(|farmhand| BusyFarmhand {
                    farmhand,
                    project: 1,
                    work_item: farmhand,
                    waiting_on_dev: false,
                    planted: true,
                })
                .collect()
        };
        assert_eq!(next_farmhand(&[], &[]), Some(0));
        assert_eq!(next_farmhand(&busy(0..3), &[]), Some(3));
        assert_eq!(next_farmhand(&busy(0..3), &[7, 5]), Some(5));
        assert_eq!(next_farmhand(&busy(0..12), &[]), None);
    }

    #[test]
    fn a_session_id_is_a_version_4_uuid() {
        assert_eq!(
            uuid_v4("00112233445566778899aabbccddeeff"),
            "00112233-4455-4677-8899-aabbccddeeff"
        );
    }
}
