use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::agent;
use crate::inbox::{self, Asker};
use crate::poll::{self, Tracker};
use crate::processes::{kill_tree, start_time};
use crate::projects::{AppState, FARMHAND_LIMIT, Failure, Project, refuse, run_command};
use crate::stream::{Event, Outcome, Status};
use crate::tracker_writes;
use crate::transcript::AgentFiles;
use crate::work_items::{Owner, WorkItem};

pub const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS runs (
        id INTEGER PRIMARY KEY,
        project_id INTEGER NOT NULL,
        work_item INTEGER NOT NULL,
        stage TEXT NOT NULL,
        state TEXT NOT NULL,
        claimed INTEGER NOT NULL,
        tracker_url TEXT
    );
    CREATE TABLE IF NOT EXISTS agents (
        id INTEGER PRIMARY KEY,
        run_id INTEGER NOT NULL,
        stage TEXT NOT NULL,
        session_id TEXT NOT NULL,
        pid INTEGER,
        pid_started TEXT,
        farmhand INTEGER,
        asking INTEGER,
        interrupted INTEGER,
        unread_prompt TEXT
    );";

/// A work item number means another work item under another Tracker URL, so a run belongs to the
/// URL it started under. Runs once every run has the column: a file from before it gets it late.
pub const RUNS_BY_TRACKER: &str = "
    UPDATE runs SET tracker_url = (SELECT tracker_url FROM projects WHERE id = project_id)
        WHERE tracker_url IS NULL;
    DROP INDEX IF EXISTS one_unfinished_run;
    CREATE UNIQUE INDEX IF NOT EXISTS one_unfinished_run_per_tracker
        ON runs (project_id, tracker_url, work_item) WHERE state NOT IN ('stopped', 'finished');";

/// Narrows the runs of project `?1` to those of the Tracker URL it has now.
const OF_ITS_TRACKER: &str = "tracker_url = (SELECT tracker_url FROM projects WHERE id = ?1)";

const TRIAGE: &str = "triage";
const JUDGING_MODEL: &str = "opus";
const RELEASE: &[&str] = &["--remove-assignee", "@me"];

/// A run with its latest agent.
struct Run {
    id: i64,
    project: Project,
    tracker: Tracker,
    number: i64,
    claimed: bool,
    worktree: PathBuf,
    agent: i64,
    session_id: String,
    farmhand: Option<i64>,
}

impl Run {
    fn asker(&self) -> Asker<'static> {
        Asker {
            project: self.project.id,
            work_item: self.number,
            run: self.id,
            stage: TRIAGE,
            agent: self.agent,
        }
    }
}

/// The dev's Pause or Stop of a run with a live agent.
pub struct Halt {
    stop: bool,
    /// Gets the result once the agent has ended and the run is stored.
    done: oneshot::Sender<Result<(), String>>,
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
    /// By the dev's Pause or Stop, so a paused run goes on with Resume, not with Retry stage.
    interrupted: bool,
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
        self.busy_with(&self.planting.lock().unwrap())
    }

    fn busy_with(&self, planting: &BTreeMap<(i64, i64), i64>) -> Vec<BusyFarmhand> {
        let mut busy = self.rows(
            "SELECT DISTINCT a.farmhand, r.project_id, r.work_item, r.state = 'paused'
                OR EXISTS (SELECT 1 FROM inbox i WHERE i.run_id = r.id)
             FROM agents a JOIN runs r ON r.id = a.run_id
             WHERE r.state NOT IN ('stopped', 'finished') AND a.farmhand IS NOT NULL",
            [],
            |r| {
                Ok(BusyFarmhand {
                    farmhand: r.get(0)?,
                    project: r.get(1)?,
                    work_item: r.get(2)?,
                    waiting_on_dev: r.get(3)?,
                    planted: true,
                })
            },
        );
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
        self.rows(
            &format!(
                "SELECT work_item FROM runs
                 WHERE project_id = ?1 AND state NOT IN ('stopped', 'finished')
                    AND {OF_ITS_TRACKER}"
            ),
            [project_id],
            |r| r.get(0),
        )
        .into_iter()
        .collect()
    }

    /// Every run of the project by work item number, the newest first.
    pub fn listed_runs(&self, project_id: i64) -> BTreeMap<i64, Vec<ListedRun>> {
        let rows = self.rows(
            &format!(
                "SELECT r.work_item, r.id, r.stage, r.state, MAX(a.id), a.interrupted IS NOT NULL
                 FROM runs r JOIN agents a ON a.run_id = r.id
                 WHERE r.project_id = ?1 AND r.{OF_ITS_TRACKER}
                 GROUP BY r.id ORDER BY r.id DESC"
            ),
            [project_id],
            |r| {
                let (id, agent) = (r.get(1)?, r.get(4)?);
                let run = ListedRun {
                    id,
                    stage: r.get(2)?,
                    state: r.get(3)?,
                    agent,
                    interrupted: r.get(5)?,
                    last_event_at: AgentFiles::of(self, id, agent).last_event_at().ok(),
                };
                Ok((r.get(0)?, run))
            },
        );
        let mut runs: BTreeMap<i64, Vec<ListedRun>> = BTreeMap::new();
        for (work_item, run) in rows {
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

    /// The agents that worked on the same stage of the run before this one, the oldest first.
    // shortcut: takes them all for one line of attempts, until a stage has several agents at once.
    pub fn earlier_agents(&self, agent: i64) -> Vec<i64> {
        self.rows(
            "SELECT e.id FROM agents a
             JOIN agents e ON e.run_id = a.run_id AND e.stage = a.stage AND e.id < a.id
             WHERE a.id = ?1 ORDER BY e.id",
            [agent],
            |r| r.get(0),
        )
    }

    /// Stores the run with its first agent, before the spawn, so the session id is known even if
    /// the process dies at once.
    fn add_run(
        &self,
        project: &Project,
        work_item: i64,
        claimed: bool,
        farmhand: i64,
    ) -> rusqlite::Result<i64> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO runs (project_id, work_item, stage, state, claimed, tracker_url)
             VALUES (?1, ?2, ?3, 'running', ?4, ?5)",
            params![project.id, work_item, TRIAGE, claimed, project.tracker_url],
        )?;
        let run = tx.last_insert_rowid();
        let session_id = new_session_id(&tx)?;
        add_agent(&tx, run, &session_id, Some(farmhand))?;
        tx.commit()?;
        Ok(run)
    }

    fn run(&self, id: i64) -> Option<Run> {
        type Row = (i64, String, i64, bool, i64, String, Option<i64>);
        let row: rusqlite::Result<Row> = self.db.lock().unwrap().query_row(
            "SELECT r.project_id, r.tracker_url, r.work_item, r.claimed, a.id, a.session_id,
                a.farmhand
             FROM runs r JOIN agents a ON a.run_id = r.id
             WHERE r.id = ?1 ORDER BY a.id DESC LIMIT 1",
            [id],
            |r| r.try_into(),
        );
        let (project, tracker_url, number, claimed, agent, session_id, farmhand) = row.ok()?;
        let mut project = self.project(project)?;
        // The run stays with the tracker it started under, whatever the project reads now.
        project.tracker_url = tracker_url;
        let tracker = Tracker::of(&project.tracker_url).ok()?;
        Some(Run {
            id,
            worktree: triage_worktree(self, project.id, &tracker, number),
            tracker,
            project,
            number,
            claimed,
            agent,
            session_id,
            farmhand,
        })
    }

    /// Gives a paused run its next agent. Returns whether that agent resumes the session of the
    /// one before and the prompt that one never got to, or `None` when the run is not paused.
    fn start_retry(&self, run: &Run) -> rusqlite::Result<Option<(bool, Option<String>)>> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        if !take_paused(&tx, run.id)? {
            return Ok(None);
        }
        // An agent that was interrupted or asking had not failed. A session holds something once one
        // of its agents began, and an agent shares it only with those it resumed.
        let sql = "SELECT asking IS NOT NULL OR interrupted IS NOT NULL AND (unread_prompt IS NULL
                OR EXISTS (SELECT 1 FROM agents e
                    WHERE e.session_id = a.session_id AND e.id < a.id)), unread_prompt
             FROM agents a WHERE id = ?1";
        let (resume, unread): (bool, Option<String>) =
            tx.query_row(sql, [run.agent], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let session_id = if resume {
            run.session_id.clone()
        } else {
            new_session_id(&tx)?
        };
        add_agent(&tx, run.id, &session_id, run.farmhand)?;
        inbox::delete_notices_of(&tx, run.id)?;
        tx.commit()?;
        Ok(Some((resume, unread)))
    }

    fn set_interrupted(&self, agent: i64, unread_prompt: Option<&str>) -> rusqlite::Result<()> {
        let db = self.db.lock().unwrap();
        db.execute(
            "UPDATE agents SET interrupted = 1, unread_prompt = ?1 WHERE id = ?2",
            params![unread_prompt, agent],
        )?;
        Ok(())
    }

    /// `notice` is its reason and body.
    fn pause_run(&self, run: &Run, notice: Option<(Status, &str)>) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute("UPDATE runs SET state = 'paused' WHERE id = ?1", [run.id])?;
        if let Some((reason, body)) = notice {
            inbox::insert_notice(&tx, &run.asker(), reason.name(), body)?;
        }
        tx.commit()
    }

    /// `state` is stopped or finished.
    fn end_run(&self, run: &Run, state: &str) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE runs SET state = ?1 WHERE id = ?2",
            params![state, run.id],
        )?;
        inbox::delete_notices_of(&tx, run.id)?;
        tx.commit()?;
        self.freed_farmhands.lock().unwrap().extend(run.farmhand);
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

/// Takes a paused run, so no other command can. `false` when the run is not paused.
fn take_paused(db: &Connection, run: i64) -> rusqlite::Result<bool> {
    let sql = "UPDATE runs SET state = 'running' WHERE id = ?1 AND state = 'paused'";
    Ok(db.execute(sql, [run])? == 1)
}

fn add_agent(
    db: &Connection,
    run: i64,
    session_id: &str,
    farmhand: Option<i64>,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO agents (run_id, stage, session_id, farmhand) VALUES (?1, ?2, ?3, ?4)",
        params![run, TRIAGE, session_id, farmhand],
    )?;
    Ok(())
}

fn new_session_id(db: &Connection) -> rusqlite::Result<String> {
    let hex: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    Ok(uuid_v4(&hex))
}

/// Names the repo too: a run outlives a change of its project's Tracker URL.
fn triage_worktree(state: &AppState, project: i64, tracker: &Tracker, number: i64) -> PathBuf {
    let repo = tracker.repo().replace('/', "_");
    let name = format!("triage-{project}-{repo}-{number}");
    state.data_dir.join("worktrees").join(name)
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
    let args = [&["-C", clone_path], args].concat();
    run_command("git", &args).await.map(drop)
}

async fn cut_worktree(clone_path: &str, worktree: &Path) -> Result<(), String> {
    let path = worktree.to_string_lossy();
    if worktree.exists() {
        tokio::fs::remove_dir_all(worktree)
            .await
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

async fn remove_worktree(clone_path: &str, worktree: &Path) {
    let path = worktree.to_string_lossy();
    if let Err(e) = git(clone_path, &["worktree", "remove", "--force", &path]).await {
        eprintln!("could not remove {path}: {e}");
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
            let prompt = triage_prompt(&run);
            launch(&state, run, prompt, false);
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
    let worktree = triage_worktree(state, project.id, &tracker, number);
    cut_worktree(&project.clone_path, &worktree)
        .await
        .map_err(failed)?;
    let ready_tags = item.ready_tags().join(",");
    let (mut claimed, mut untagged) = (false, false);
    let started = async {
        if item.owner == Owner::Unassigned {
            claimed = tracker.edit(number, &["--add-assignee", "@me"]).await?;
        }
        if !ready_tags.is_empty() {
            untagged = tracker
                .edit(number, &["--remove-label", &ready_tags])
                .await?;
        }
        let id = state
            .add_run(&project, number, claimed, farmhand)
            .map_err(|e| format!("could not store the run: {e}"))?;
        state.run(id).ok_or("could not read the stored run".into())
    }
    .await;
    match started {
        Ok(run) => Ok(run),
        Err(e) => {
            if claimed && let Err(e) = tracker.edit(number, RELEASE).await {
                eprintln!("could not release the claim on #{number}: {e}");
            }
            if untagged && let Err(e) = tracker.edit(number, &["--add-label", &ready_tags]).await {
                eprintln!("could not put the ready tags back on #{number}: {e}");
            }
            remove_worktree(&project.clone_path, &worktree).await;
            Err(failed(e))
        }
    }
}

/// Starts the run's latest agent in the background.
fn launch(state: &Arc<AppState>, run: Run, prompt: String, resume: bool) {
    let (sender, commands) = mpsc::unbounded_channel();
    state.halts.lock().unwrap().insert(run.id, sender);
    tokio::spawn(run_triage(state.clone(), run, prompt, resume, commands));
}

async fn run_triage(
    state: Arc<AppState>,
    run: Run,
    prompt: String,
    resume: bool,
    mut commands: mpsc::UnboundedReceiver<Halt>,
) {
    let mut halts = vec![];
    let on_halt = async {
        match commands.recv().await {
            Some(halt) => halts.push(halt),
            None => std::future::pending().await,
        }
    };
    let outcome = run_agent(&state, &run, &prompt, resume, on_halt).await;
    state.halts.lock().unwrap().remove(&run.id);
    // These came while the agent was ending, such as a Stop after a Pause.
    while let Ok(halt) = commands.try_recv() {
        halts.push(halt);
    }
    let stopped = halts.iter().any(|h| h.stop);
    let ended_badly = matches!(outcome.status, Status::Failed | Status::Blocked);
    let notice = ended_badly.then_some((outcome.status, outcome.summary.as_str()));
    let result = if stopped {
        stop_run(&state, &run, notice).await
    } else {
        // A stage that got done before the dev's Pause reached it goes on.
        let stored = if outcome.status == Status::Done {
            match wind_up(&state, &run, false).await {
                Ok(()) => state.end_run(&run, "finished"),
                Err(e) => {
                    let summary = &outcome.summary;
                    let e = format!(
                        "The stage got done, but the run could not end: {e}\n\nWhat the stage did: {summary}"
                    );
                    // The prompt of a retry reads it from here.
                    let file = AgentFiles::of(&state, run.id, run.agent).outcome;
                    if let Err(e) = std::fs::write(file, json!(failed(e.clone())).to_string()) {
                        eprintln!("could not write the outcome of run {}: {e}", run.id);
                    }
                    state.pause_run(&run, Some((Status::Failed, &e)))
                }
            }
        } else {
            state.pause_run(&run, notice)
        };
        stored.map_err(|e| format!("could not store the end of run {}: {e}", run.id))
    };
    if let Err(e) = &result {
        eprintln!("{e}");
    }
    poll::refresh(&state, run.project.id);
    for halt in halts {
        let _ = halt.done.send(result.clone());
    }
}

/// An error leaves the run paused, so it still remembers a claim that was not released. `notice` is
/// for that case.
async fn stop_run(
    state: &AppState,
    run: &Run,
    notice: Option<(Status, &str)>,
) -> Result<(), String> {
    let ended = wind_up(state, run, true).await;
    let stored = match &ended {
        Ok(()) => state.end_run(run, "stopped"),
        Err(_) => state.pause_run(run, notice),
    };
    stored.map_err(|e| format!("could not store the end of run {}: {e}", run.id))?;
    ended
}

/// Releases the claim, unless the triage left a ready tag, and removes the worktree.
async fn wind_up(state: &AppState, run: &Run, stopped: bool) -> Result<(), String> {
    let number = run.number;
    let release = run.claimed && (stopped || !has_ready_tag(run).await?);
    if release {
        run.tracker.edit(number, RELEASE).await?;
    }
    remove_worktree(&run.project.clone_path, &run.worktree).await;
    match run.tracker.read_issue(number).await {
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

async fn has_ready_tag(run: &Run) -> Result<bool, String> {
    let item = run.tracker.read_issue(run.number).await?;
    Ok(item.is_some_and(|i| !i.ready_tags().is_empty()))
}

/// Ends the live agent of a run and waits until the run is stored. `None` when no agent is live.
async fn halt(state: &AppState, run: i64, stop: bool) -> Option<Result<(), String>> {
    let (done, ended) = oneshot::channel();
    // Sent under the lock, so the run's task finds it if it has just taken its own entry away.
    let _ = state
        .halts
        .lock()
        .unwrap()
        .get(&run)?
        .send(Halt { stop, done });
    let lost = |_| Err("the run ended without an answer".into());
    Some(ended.await.unwrap_or_else(lost))
}

fn not_now() -> Failure {
    let message = "The run is not paused, and no agent of it is live";
    refuse(StatusCode::CONFLICT, message)
}

fn not_stored(e: rusqlite::Error) -> Failure {
    refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("not saved: {e}"))
}

fn run_or_404(state: &AppState, id: i64) -> Result<Run, Failure> {
    state
        .run(id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such run"))
}

fn ended(result: Result<(), String>) -> Result<Json<Value>, Failure> {
    result
        .map(|()| Json(json!({})))
        .map_err(|e| refuse(StatusCode::BAD_GATEWAY, e))
}

pub async fn pause(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    ended(halt(&state, id, false).await.ok_or_else(not_now)?)
}

pub async fn stop(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    if let Some(result) = halt(&state, id, true).await {
        return ended(result);
    }
    let run = run_or_404(&state, id)?;
    if !take_paused(&state.db.lock().unwrap(), id).map_err(not_stored)? {
        return Err(not_now());
    }
    // A task of its own: a closed browser tab must not cut the claim release in half.
    let stopping = tokio::spawn(async move {
        // A run that ended badly has its Notice already.
        let result = stop_run(&state, &run, None).await;
        poll::refresh(&state, run.project.id);
        result
    });
    ended(stopping.await.unwrap_or_else(|e| Err(e.to_string())))
}

#[derive(Deserialize)]
pub struct Retry {
    #[serde(default)]
    note: String,
}

pub async fn retry(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    Json(Retry { note }): Json<Retry>,
) -> Result<Json<Value>, Failure> {
    let before = run_or_404(&state, id)?;
    let (resume, unread) = state
        .start_retry(&before)
        .map_err(not_stored)?
        .ok_or_else(not_now)?;
    let run = run_or_404(&state, id)?;
    let mut prompt = if let Some(unread) = unread {
        unread
    } else if resume {
        "Continue. If a question of yours got no answer, ask it again. A command that was cut off may have had its effect, so check before you repeat it.".into()
    } else {
        let files = AgentFiles::of(&state, id, before.agent);
        let outcome = std::fs::read_to_string(files.outcome).unwrap_or_default();
        triage_prompt(&run) + &retry_prompt(&outcome)
    };
    if !note.trim().is_empty() {
        prompt += &format!("\n\nThe dev's note:\n{}\n", note.trim());
    }
    let project = run.project.id;
    launch(&state, run, prompt, resume);
    poll::refresh(&state, project);
    Ok(Json(json!({})))
}

const WRITES_OFF: &str = "
Tracker writes are switched off. This wins over everything above: post no comment and change no label, assignee or anything else on the tracker, by any command. Reading is fine, but not through `gh api`. Put the label you would set and the full comment you would post in the summary. The status is done when you have decided both.
";

fn retry_prompt(outcome: &str) -> String {
    let ended = match serde_json::from_str(outcome) {
        Ok(Outcome { status, summary }) => format!("{}: {summary}", status.name()),
        Err(_) => "It left no outcome.".into(),
    };
    format!(
        "
This is a retry. An agent before you began this stage, and the run paused. Some of its work may be in place, such as a comment, a label or a file in the worktree, so check before you repeat it. How it ended:
{ended}"
    )
}

fn failed(summary: String) -> Outcome {
    Outcome {
        status: Status::Failed,
        summary,
    }
}

async fn run_agent(
    state: &AppState,
    run: &Run,
    prompt: &str,
    resume: bool,
    halt: impl Future<Output = ()>,
) -> Outcome {
    let agent = run.agent;
    let line = AtomicU64::new(0);
    let (began, halted) = (AtomicBool::new(false), AtomicBool::new(false));
    let halt = async {
        halt.await;
        halted.store(true, Ordering::Relaxed);
    };
    // Every event names its line in the stream log. Stage boundaries take the places around it.
    let forward = |mut events: Vec<Event>| {
        let line = line.fetch_add(1, Ordering::Relaxed);
        // What comes after the interrupt can be the CLI's own words.
        if !halted.load(Ordering::Relaxed) && events.iter().any(Event::is_from_the_agent) {
            began.store(true, Ordering::Relaxed);
        }
        if events.is_empty() {
            events.push(Event::Activity);
        }
        for event in events {
            let message = json!({"project": run.project.id, "workItem": run.number,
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
        let writes = tracker_writes::are_on();
        let prompt = match (writes, resume) {
            (false, _) => format!("{prompt}\n{WRITES_OFF}"),
            // The session may have begun while they were off.
            (true, true) => format!("{prompt}\nTracker writes are switched on."),
            (true, false) => prompt.into(),
        };
        let mut child = agent::spawn_read_only(
            &run.worktree,
            &run.session_id,
            resume,
            JUDGING_MODEL,
            writes,
        )
        .map_err(|e| format!("could not start claude: {e}"))?;
        let mut started = String::new();
        if let Some(pid) = child.id() {
            started = start_time(pid).await;
            state
                .set_agent_process(agent, pid, &started)
                .map_err(|e| format!("could not store the agent's process: {e}"))?;
        }
        let asker = run.asker();
        let ask = |asking| {
            began.store(true, Ordering::Relaxed);
            state
                .ask(&asker, asking)
                .map_err(|e| format!("could not store the question: {e}"))
        };
        let result =
            agent::converse(&mut child, &prompt, log, &forward, ask, halt, state.grace).await;
        // An agent that ended by itself has no id any more, so nothing of it is killed.
        if let Some(pid) = child.id() {
            kill_tree(pid, &started).await;
            let _ = child.kill().await;
        }
        result
    }
    .await;
    if let Err(e) = state.close_questions(agent) {
        eprintln!("could not close the questions of agent {agent}: {e}");
    }
    let mut outcome = result.unwrap_or_else(failed);
    if let Err(e) = std::fs::write(&files.outcome, json!(outcome).to_string()) {
        outcome = failed(format!("could not write the outcome file: {e}"));
    }
    if outcome.status == Status::Interrupted {
        // The CLI may not have read the prompt yet. Sending it twice does no harm: nothing was done.
        let unread = (!began.load(Ordering::Relaxed)).then_some(prompt);
        if let Err(e) = state.set_interrupted(agent, unread) {
            eprintln!("could not store the interrupt of agent {agent}: {e}");
        }
    }
    forward(vec![Event::StageEnd {
        outcome: outcome.clone(),
    }]);
    outcome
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
        number = run.number,
        repo = run.tracker.repo(),
        url = format_args!("{}/issues/{}", run.project.tracker_url, run.number),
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
