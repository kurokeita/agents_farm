use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};

use crate::agent::{self, Handlers, Spawn};
use crate::branch;
use crate::inbox::{self, Asker, RUN_FINISHED};
use crate::poll::{self, PollResult, Repo, Tracker};
use crate::processes::{kill_tree, start_time};
use crate::projects::{
    AppState, FARMHAND_LIMIT, Failure, Project, Settings, host_and_path, refuse, run_command,
};
use crate::run_settings::RunSettings;
use crate::stages::{self, Stage, Work};
use crate::stream::{Event, Outcome, Status};
use crate::tracker_writes;
use crate::transcript::AgentFiles;
use crate::work_items::{Owner, State as LocalState, WorkItem};

pub const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS runs (
        id INTEGER PRIMARY KEY,
        project_id INTEGER NOT NULL,
        work_item INTEGER NOT NULL,
        stage TEXT NOT NULL,
        state TEXT NOT NULL,
        claimed INTEGER NOT NULL,
        tracker_url TEXT,
        branch TEXT,
        settings TEXT,
        planted INTEGER,
        clone_path TEXT,
        repo_url TEXT,
        run_settings TEXT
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

pub const RELEASE: &[&str] = &["--remove-assignee", "@me"];

/// A run start whose tracker writes are still on their way.
#[derive(Clone, Copy)]
pub struct Planting {
    farmhand: i64,
    /// Where the work item shows as pending.
    pub state: LocalState,
    /// From the seed bag, so the farmhand fetches the seed first.
    planted: bool,
}

struct Start {
    stage: Stage,
    settings: RunSettings,
}

/// A run with its latest agent.
struct Run {
    id: i64,
    stage: Stage,
    settings: RunSettings,
    /// `None` for a triage run.
    branch: Option<String>,
    /// With the tracker and the settings that the run started with.
    project: Project,
    tracker: Repo,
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
            stage: self.stage.name(),
            agent: self.agent,
        }
    }

    fn issue_url(&self) -> String {
        format!("{}/issues/{}", self.project.tracker_url, self.number)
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
    /// Those the run has reached, in order.
    stages: Vec<ReachedStage>,
    /// What no agent has read yet, the oldest first.
    feedback: Vec<String>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
struct ReachedStage {
    stage: String,
    /// The latest one.
    agent: i64,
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

    fn busy_with(&self, planting: &BTreeMap<(i64, i64), Planting>) -> Vec<BusyFarmhand> {
        let mut busy = self.rows(
            "SELECT DISTINCT a.farmhand, r.project_id, r.work_item, r.state = 'paused'
                OR EXISTS (SELECT 1 FROM inbox i WHERE i.run_id = r.id),
                COALESCE(r.planted, 1)
             FROM agents a JOIN runs r ON r.id = a.run_id
             WHERE r.state NOT IN ('stopped', 'finished') AND a.farmhand IS NOT NULL",
            [],
            |r| {
                Ok(BusyFarmhand {
                    farmhand: r.get(0)?,
                    project: r.get(1)?,
                    work_item: r.get(2)?,
                    waiting_on_dev: r.get(3)?,
                    planted: r.get(4)?,
                })
            },
        );
        for (&(project, work_item), planting) in planting {
            let Planting {
                farmhand, planted, ..
            } = *planting;
            if busy.iter().all(|b| b.farmhand != farmhand) {
                busy.push(BusyFarmhand {
                    farmhand,
                    project,
                    work_item,
                    waiting_on_dev: false,
                    planted,
                });
            }
        }
        busy
    }

    /// Marks the work item as planting. The run's first agent counts from here on.
    fn take_farmhand(
        &self,
        project_id: i64,
        number: i64,
        stage: Stage,
    ) -> Result<Planting, Failure> {
        let has_plot = |polls: &BTreeMap<i64, PollResult>| {
            polls.get(&project_id).is_some_and(|p| p.has_plot(number))
        };
        let planted = !has_plot(&self.polls.lock().unwrap());
        let mut planting = self.planting.lock().unwrap();
        let busy = self.busy_with(&planting);
        if planting.contains_key(&(project_id, number))
            || self.unfinished_runs(project_id).contains_key(&number)
        {
            let message = format!("#{number} already has an unfinished run");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        if self
            .moving
            .lock()
            .unwrap()
            .contains_key(&(project_id, number))
        {
            let message = format!("#{number} is being moved");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        let mut freed = self.freed_farmhands.lock().unwrap();
        let farmhand = next_farmhand(&busy, &freed).ok_or_else(|| {
            let message = format!("all {FARMHAND_LIMIT} farmhands are busy");
            refuse(StatusCode::CONFLICT, message)
        })?;
        freed.retain(|f| *f != farmhand);
        let taken = Planting {
            farmhand,
            state: stage.work_item_state(),
            planted,
        };
        planting.insert((project_id, number), taken);
        Ok(taken)
    }

    /// By work item number, each with the local state it gives.
    pub fn unfinished_runs(&self, project_id: i64) -> BTreeMap<i64, LocalState> {
        self.rows(
            &format!(
                "SELECT work_item, stage FROM runs
                 WHERE project_id = ?1 AND state NOT IN ('stopped', 'finished')
                    AND {OF_ITS_TRACKER}"
            ),
            [project_id],
            |r| Ok((r.get(0)?, stage_in(r, 1)?.work_item_state())),
        )
        .into_iter()
        .collect()
    }

    /// Every run of the project by work item number, the newest first.
    pub fn listed_runs(&self, project_id: i64) -> BTreeMap<i64, Vec<ListedRun>> {
        let reached = self.rows(
            "SELECT a.run_id, a.stage, MAX(a.id) FROM agents a JOIN runs r ON r.id = a.run_id
             WHERE r.project_id = ?1 GROUP BY a.run_id, a.stage ORDER BY MIN(a.id)",
            [project_id],
            |r| {
                let (stage, agent) = (r.get(1)?, r.get(2)?);
                Ok((r.get::<_, i64>(0)?, ReachedStage { stage, agent }))
            },
        );
        let mut stages: BTreeMap<i64, Vec<ReachedStage>> = BTreeMap::new();
        for (run, stage) in reached {
            stages.entry(run).or_default().push(stage);
        }
        let unread = self.rows(
            "SELECT f.run_id, f.text FROM feedback f JOIN runs r ON r.id = f.run_id
             WHERE r.project_id = ?1 ORDER BY f.id",
            [project_id],
            |r| Ok((r.get::<_, i64>(0)?, r.get(1)?)),
        );
        let mut feedback: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        for (run, text) in unread {
            feedback.entry(run).or_default().push(text);
        }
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
                    stages: stages.remove(&id).unwrap_or_default(),
                    feedback: feedback.remove(&id).unwrap_or_default(),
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
        Start { stage, settings }: &Start,
        branch: Option<&str>,
        claimed: bool,
        planting: Planting,
    ) -> rusqlite::Result<i64> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO runs (project_id, work_item, stage, state, claimed, tracker_url, branch,
                settings, planted, clone_path, repo_url, run_settings)
             VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                project.id,
                work_item,
                stage.name(),
                claimed,
                project.tracker_url,
                branch,
                json!(project.settings).to_string(),
                planting.planted,
                project.clone_path,
                project.repo_url,
                json!(settings).to_string(),
            ],
        )?;
        let run = tx.last_insert_rowid();
        let session_id = new_uuid(&tx)?;
        add_agent(&tx, run, *stage, &session_id, Some(planting.farmhand))?;
        tx.commit()?;
        Ok(run)
    }

    /// Hands the run on to a fresh agent of `stage`, on the same farmhand.
    fn enter_stage(&self, run: &Run, stage: Stage) -> Result<Run, String> {
        let stored = || {
            let mut db = self.db.lock().unwrap();
            let tx = db.transaction()?;
            tx.execute(
                "UPDATE runs SET stage = ?1 WHERE id = ?2",
                params![stage.name(), run.id],
            )?;
            let session_id = new_uuid(&tx)?;
            add_agent(&tx, run.id, stage, &session_id, run.farmhand)?;
            tx.commit()
        };
        stored().map_err(|e: rusqlite::Error| format!("could not store the next stage: {e}"))?;
        self.run(run.id)
            .ok_or_else(|| "could not read the stored run".into())
    }

    /// The outcome of the stage before the one the run is in.
    fn previous_outcome(&self, run: &Run) -> Option<Outcome> {
        let agent = self.db.lock().unwrap().query_row(
            "SELECT id FROM agents WHERE run_id = ?1 AND stage != ?2 ORDER BY id DESC LIMIT 1",
            params![run.id, run.stage.name()],
            |r| r.get(0),
        );
        let outcome = std::fs::read(AgentFiles::of(self, run.id, agent.ok()?).outcome);
        serde_json::from_slice(&outcome.ok()?).ok()
    }

    fn run(&self, id: i64) -> Option<Run> {
        type Row = (i64, String, i64, bool, i64, String, Option<i64>);
        type OfTheRun = (Stage, Option<String>, Option<String>, Option<String>);
        type Clone = (Option<String>, Option<String>);
        let row: rusqlite::Result<(Row, OfTheRun, Clone)> = self.db.lock().unwrap().query_row(
            "SELECT r.project_id, r.tracker_url, r.work_item, r.claimed, a.id, a.session_id,
                a.farmhand, r.stage, r.branch, r.settings, r.clone_path, r.repo_url, r.run_settings
             FROM runs r JOIN agents a ON a.run_id = r.id
             WHERE r.id = ?1 ORDER BY a.id DESC LIMIT 1",
            [id],
            |r| {
                let of_the_run = (stage_in(r, 7)?, r.get(8)?, r.get(9)?, r.get(12)?);
                Ok((r.try_into()?, of_the_run, (r.get(10)?, r.get(11)?)))
            },
        );
        let (row, (stage, branch, settings, run_settings), (clone_path, repo_url)) = row.ok()?;
        let (project, tracker_url, number, claimed, agent, session_id, farmhand) = row;
        let mut project = self.project(project)?;
        // The run stays with the tracker it started under, whatever the project reads now.
        project.tracker_url = tracker_url;
        project.settings = Settings::stored(settings);
        // A run from before these columns has neither.
        project.clone_path = clone_path.unwrap_or(project.clone_path);
        project.repo_url = repo_url.unwrap_or(project.repo_url);
        let tracker = Repo::of(&project.tracker_url)?;
        Some(Run {
            id,
            stage,
            settings: RunSettings::stored(run_settings),
            branch,
            worktree: worktree_of(self, project.id, &tracker, number, stage),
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
            new_uuid(&tx)?
        };
        add_agent(&tx, run.id, run.stage, &session_id, run.farmhand)?;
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

    /// `state` is stopped or finished. `summary` goes to the dev as a Notice.
    fn end_run(&self, run: &Run, state: &str, summary: Option<&str>) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "UPDATE runs SET state = ?1 WHERE id = ?2",
            params![state, run.id],
        )?;
        inbox::delete_notices_of(&tx, run.id)?;
        if let Some(summary) = summary {
            inbox::insert_notice(&tx, &run.asker(), RUN_FINISHED, summary)?;
        }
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

fn stage_in(row: &Row, column: usize) -> rusqlite::Result<Stage> {
    let name: String = row.get(column)?;
    Stage::named(&name).ok_or(rusqlite::Error::InvalidQuery)
}

fn add_agent(
    db: &Connection,
    run: i64,
    stage: Stage,
    session_id: &str,
    farmhand: Option<i64>,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO agents (run_id, stage, session_id, farmhand) VALUES (?1, ?2, ?3, ?4)",
        params![run, stage.name(), session_id, farmhand],
    )?;
    Ok(())
}

pub fn new_uuid(db: &Connection) -> rusqlite::Result<String> {
    let hex: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    Ok(uuid_v4(&hex))
}

/// Names the repo too: a run outlives a change of its project's Tracker URL.
fn worktree_of(
    state: &AppState,
    project: i64,
    tracker: &Repo,
    number: i64,
    stage: Stage,
) -> PathBuf {
    let repo = tracker.path().replace('/', "_");
    let kind = if stage == Stage::Triage {
        "triage"
    } else {
        "work"
    };
    let name = format!("{kind}-{project}-{repo}-{number}");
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

/// On the new branch `branch`, or detached with `None`.
async fn cut_worktree(
    clone_path: &str,
    worktree: &Path,
    branch: Option<&str>,
) -> Result<(), String> {
    let path = worktree.to_string_lossy();
    if worktree.exists() {
        // shortcut: the dev clears it by hand, until a new run takes over the kept worktree.
        if branch.is_some() {
            return Err(format!(
                "An earlier run left its worktree at {path}, and it may hold work. Remove it with `git worktree remove`, and its branch with `git branch -D`, before you start another run"
            ));
        }
        tokio::fs::remove_dir_all(worktree)
            .await
            .map_err(|e| format!("could not remove the old worktree: {e}"))?;
    }
    // A ref of its own: any other fetch in this clone rewrites FETCH_HEAD.
    let name = worktree.file_name().unwrap_or_default().to_string_lossy();
    let head = format!("refs/agents_farm/{name}");
    let fetched = format!("+HEAD:{head}");
    git(clone_path, &["fetch", "--quiet", "origin", &fetched]).await?;
    let branch_existed = match branch {
        Some(branch) => {
            let list = ["-C", clone_path, "branch", "--list", branch];
            !run_command("git", &list).await?.is_empty()
        }
        None => false,
    };
    // Forced, since git may still have the old worktree on record.
    let mut add = vec!["worktree", "add", "--force"];
    match branch {
        Some(branch) => add.extend(["-b", branch]),
        None => add.push("--detach"),
    }
    add.extend([&*path, &head]);
    let added = git(clone_path, &add).await;
    let _ = git(clone_path, &["update-ref", "-d", &head]).await;
    // A failed post-checkout hook leaves both behind. A branch from before may hold work.
    if added.is_err() && !branch_existed {
        undo_cut(clone_path, worktree, branch).await;
    }
    added
}

async fn undo_cut(clone_path: &str, worktree: &Path, branch: Option<&str>) {
    remove_worktree(clone_path, worktree).await;
    if let Some(branch) = branch
        && let Err(e) = git(clone_path, &["branch", "-D", branch]).await
    {
        eprintln!("could not delete the new branch {branch}: {e}");
    }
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
    Json(settings): Json<RunSettings>,
) -> Result<Json<Value>, Failure> {
    let stage = Stage::Triage;
    start_run(state, project_id, number, Start { stage, settings }).await
}

pub async fn work(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    Json(settings): Json<RunSettings>,
) -> Result<Json<Value>, Failure> {
    let stage = Stage::Verify;
    start_run(state, project_id, number, Start { stage, settings }).await
}

/// The tracker of a project that the factory can write to, or why it cannot do `what`.
pub fn writable(project: &Project, what: &str) -> Result<Repo, Failure> {
    match Tracker::of(project) {
        Some(Tracker::GitHub(repo)) => Ok(repo),
        Some(Tracker::AzureDevOps(_)) => {
            let message = format!(
                "The factory only reads Azure DevOps so far, so it cannot {what} this work item"
            );
            Err(refuse(StatusCode::CONFLICT, message))
        }
        None => {
            let message = "unreadable tracker URL";
            Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, message))
        }
    }
}

async fn start_run(
    state: Arc<AppState>,
    project_id: i64,
    number: i64,
    start: Start,
) -> Result<Json<Value>, Failure> {
    let project = state
        .project(project_id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    let tracker = writable(&project, "start a run on")?;
    start.settings.check(&project.settings)?;
    let planting = state.take_farmhand(project_id, number, start.stage)?;
    // A task of its own: a closed browser tab must not cut the tracker writes in half.
    let starting = tokio::spawn(async move {
        poll::refresh(&state, project_id);
        let result = prepare_run(&state, project, tracker, number, start, planting).await;
        state.planting.lock().unwrap().remove(&(project_id, number));
        if result.is_err() {
            let farmhand = planting.farmhand;
            state.freed_farmhands.lock().unwrap().push(farmhand);
        }
        poll::refresh(&state, project_id);
        result.map(|run| {
            let id = run.id;
            let prompt = stage_prompt(&state, &run);
            launch(&state, run, prompt, false);
            Json(json!({"run": id}))
        })
    });
    starting
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))
}

/// Cuts the worktree, makes the tracker writes and stores the run. A failure undoes all of it.
async fn prepare_run(
    state: &AppState,
    project: Project,
    tracker: Repo,
    number: i64,
    start: Start,
    planting: Planting,
) -> Result<Run, Failure> {
    let stage = start.stage;
    let failed = |e: String| refuse(StatusCode::BAD_GATEWAY, e);
    let triages = stage == Stage::Triage;
    let item = tracker
        .read_issue(number)
        .await
        .map_err(failed)?
        .filter(|item| {
            if triages {
                item.can_be_triaged()
            } else {
                item.can_be_worked_on()
            }
        })
        .ok_or_else(|| {
            let done = if triages { "triaged" } else { "worked on" };
            let message = format!("#{number} cannot be {done} in its present state");
            refuse(StatusCode::CONFLICT, message)
        })?;
    let worktree = worktree_of(state, project.id, &tracker, number, stage);
    let branch = if triages {
        None
    } else {
        Some(branch_name(&project, &item).await.map_err(failed)?)
    };
    cut_worktree(&project.clone_path, &worktree, branch.as_deref())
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
            .add_run(
                &project,
                number,
                &start,
                branch.as_deref(),
                claimed,
                planting,
            )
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
            undo_cut(&project.clone_path, &worktree, branch.as_deref()).await;
            Err(failed(e))
        }
    }
}

async fn branch_name(project: &Project, item: &WorkItem) -> Result<String, String> {
    let template = &project.settings.branch_name_template;
    let user = if template.contains("{user}") {
        let config = ["-C", &project.clone_path, "config", "user.name"];
        run_command("git", &config)
            .await
            .map_err(|_| "The branch name template has {user}, but git has no user.name")?
    } else {
        String::new()
    };
    let kind = item.branch_kind();
    Ok(branch::name(
        template,
        kind,
        item.number,
        &item.title,
        &user,
    ))
}

fn stage_prompt(state: &AppState, run: &Run) -> String {
    let (tracker, issue_url) = (run.tracker.path(), run.issue_url());
    let instructions =
        stages::instructions(&run.settings.instruction_files, &run.project.clone_path);
    let Some(branch) = &run.branch else {
        return stages::triage_prompt(run.number, &tracker, &issue_url) + &instructions;
    };
    let repo = host_and_path(&run.project.repo_url).map(|(_, repo)| repo);
    let prompt = Work {
        stage: run.stage,
        number: run.number,
        tracker: &tracker,
        issue_url: &issue_url,
        repo: repo.as_ref().unwrap_or(&tracker),
        branch,
        gates: &run.project.settings.quality_gate_commands,
        previous: state.previous_outcome(run).as_ref(),
    }
    .prompt();
    prompt + &instructions
}

/// Starts the run's latest agent in the background.
fn launch(state: &Arc<AppState>, run: Run, prompt: String, resume: bool) {
    let (sender, commands) = mpsc::unbounded_channel();
    state.halts.lock().unwrap().insert(run.id, sender);
    tokio::spawn(run_stages(state.clone(), run, prompt, resume, commands));
}

/// Runs the latest agent and then the stages after it, until one does not end done or the dev
/// halts the run.
async fn run_stages(
    state: Arc<AppState>,
    mut run: Run,
    mut prompt: String,
    mut resume: bool,
    mut commands: mpsc::UnboundedReceiver<Halt>,
) {
    let mut halts = vec![];
    let outcome = loop {
        let on_halt = async {
            match commands.recv().await {
                Some(halt) => halts.push(halt),
                None => std::future::pending().await,
            }
        };
        let outcome = run_agent(&state, &run, &prompt, resume, on_halt).await;
        while let Ok(halt) = commands.try_recv() {
            halts.push(halt);
        }
        let next = run.stage.next().filter(|_| outcome.status == Status::Done);
        let Some(next) = next.filter(|_| !halts.iter().any(|h| h.stop)) else {
            break outcome;
        };
        if run.stage == Stage::DraftPr {
            reread(&state, &run).await;
        }
        run = match state.enter_stage(&run, next) {
            Ok(run) => run,
            Err(e) => break failed(e),
        };
        prompt = stage_prompt(&state, &run);
        resume = false;
        if !halts.is_empty() {
            // The Pause came as the stage before ended, so Resume starts this one.
            let interrupted = Outcome::new(Status::Interrupted, "Paused before it began.");
            if let Err(e) = state.set_interrupted(run.agent, Some(&prompt)) {
                break failed(format!("could not store the pause: {e}"));
            }
            break interrupted;
        }
        poll::refresh(&state, run.project.id);
    };
    state.halts.lock().unwrap().remove(&run.id);
    // These came while the agent was ending, such as a Stop after a Pause.
    while let Ok(halt) = commands.try_recv() {
        halts.push(halt);
    }
    let stopped = halts.iter().any(|h| h.stop);
    let ended_badly = matches!(
        outcome.status,
        Status::Failed | Status::Blocked | Status::MissingSkill
    );
    let notice = ended_badly.then_some((outcome.status, outcome.summary.as_str()));
    let result = if stopped {
        stop_run(&state, &run, notice).await
    } else {
        // A stage that got done before the dev's Pause reached it goes on.
        let stored = if outcome.status == Status::Done {
            match wind_up(&state, &run, false).await {
                Ok(()) => {
                    let summary = run.branch.is_some().then_some(&*outcome.summary);
                    state.end_run(&run, "finished", summary)
                }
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
        Ok(()) => state.end_run(run, "stopped", None),
        Err(_) => state.pause_run(run, notice),
    };
    stored.map_err(|e| format!("could not store the end of run {}: {e}", run.id))?;
    ended
}

/// Releases the claim of a stopped run, and of a triage that left no ready tag. Only the worktree
/// of a triage run goes: any other holds the run's work.
async fn wind_up(state: &AppState, run: &Run, stopped: bool) -> Result<(), String> {
    let triaged = run.stage == Stage::Triage;
    let release = run.claimed && (stopped || triaged && !has_ready_tag(run).await?);
    if release {
        run.tracker.edit(run.number, RELEASE).await?;
    }
    if triaged {
        remove_worktree(&run.project.clone_path, &run.worktree).await;
    }
    reread(state, run).await;
    Ok(())
}

/// Brings in what the run changed on the tracker, ahead of the next poll.
async fn reread(state: &AppState, run: &Run) {
    poll::reread(state, run.project.id, &run.tracker, run.number).await;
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

pub fn not_stored(e: rusqlite::Error) -> Failure {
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
        stage_prompt(&state, &run) + &stages::retry(&outcome)
    };
    if !note.trim().is_empty() {
        prompt += &format!("\n\nThe dev's note:\n{}\n", note.trim());
    }
    let project = run.project.id;
    launch(&state, run, prompt, resume);
    poll::refresh(&state, project);
    Ok(Json(json!({})))
}

fn failed(summary: String) -> Outcome {
    Outcome::new(Status::Failed, summary)
}

/// Reads the outcome file that the agent of a writing stage has to leave.
fn reported(stage: Stage, file: &Path, tracker_writes: bool) -> Result<Outcome, String> {
    let written = std::fs::read(file).map_err(|_| "the agent wrote no outcome file")?;
    let outcome: Outcome = serde_json::from_slice(&written)
        .map_err(|e| format!("the agent's outcome file is not valid: {e}"))?;
    let link = outcome.pull_request.as_deref().unwrap_or_default();
    let has_link = link.starts_with("https://") || !tracker_writes;
    match outcome.status {
        Status::Interrupted => Err("the agent's outcome file has no valid status".into()),
        Status::Done if stage == Stage::DraftPr && !has_link => Err(format!(
            "the outcome file has no link to the pull request. The agent's summary: {}",
            outcome.summary
        )),
        _ => Ok(outcome),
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
    let close_questions = |ended: bool| {
        if let Err(e) = state.close_questions(agent, ended) {
            eprintln!("could not close the questions of agent {agent}: {e}");
        }
    };
    let drop_read_feedback = || {
        if let Err(e) = state.drop_read_feedback(run.id) {
            eprintln!("could not drop the read feedback of run {}: {e}", run.id);
        }
    };
    let begin = || {
        if !began.swap(true, Ordering::Relaxed) {
            drop_read_feedback();
        }
    };
    // Every event names its line in the stream log. Stage boundaries take the places around it.
    let forward = |mut events: Vec<Event>| {
        let line = line.fetch_add(1, Ordering::Relaxed);
        // What comes after the interrupt can be the CLI's own words.
        if !halted.load(Ordering::Relaxed) && events.iter().any(Event::is_from_the_agent) {
            begin();
        }
        if events.is_empty() {
            events.push(Event::Activity);
        }
        for event in events {
            let message = json!({"project": run.project.id, "workItem": run.number,
                "run": run.id, "agent": agent, "stage": run.stage.name(), "line": line, "event": event});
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
        let (queued, feedback) = state
            .listen_for_feedback(run.id)
            .map_err(|e| format!("could not read the stored feedback: {e}"))?;
        let mut prompt = stages::with_feedback(prompt, &queued);
        if !run.stage.is_read_only() {
            prompt += &stages::outcome_request(run.stage, &files.report);
        }
        match (writes, resume) {
            (false, _) => prompt += &format!("\n{}", stages::writes_off(run.stage)),
            // The session may have begun while they were off.
            (true, true) => prompt += "\nTracker writes are switched on.",
            (true, false) => {}
        }
        let mut child = agent::spawn(&Spawn {
            stage: run.stage,
            group: run.settings.group_of(run.stage),
            worktree: &run.worktree,
            run_folder: &files.folder,
            session_id: &run.session_id,
            resume,
            tracker_writes: writes,
            environment: &run.project.settings.environment_variables,
        })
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
            begin();
            state
                .ask(&asker, asking)
                .map_err(|e| format!("could not store the question: {e}"))
        };
        let read = |message: &str| {
            if let Err(e) = state.feedback_arrived(message) {
                eprintln!("could not mark feedback of run {} as read: {e}", run.id);
            }
            if began.load(Ordering::Relaxed) {
                drop_read_feedback();
            }
        };
        let handlers = Handlers {
            forward: &forward,
            ask: &ask,
            cancel_questions: &|| close_questions(false),
            read: &read,
        };
        let result = agent::converse(
            &mut child,
            &prompt,
            run.stage.skill(),
            log,
            handlers,
            feedback,
            halt,
            state.grace,
        )
        .await;
        // An agent that ended by itself has no id any more, so nothing of it is killed.
        if let Some(pid) = child.id() {
            kill_tree(pid, &started).await;
            let _ = child.kill().await;
        }
        match result? {
            Some(outcome) => Ok(outcome),
            None if halted.load(Ordering::Relaxed) && !files.report.exists() => {
                Ok(Outcome::interrupted())
            }
            None if run.stage.is_read_only() => Err("the agent ended with no outcome".into()),
            None => reported(run.stage, &files.report, writes),
        }
    }
    .await;
    state.listeners.lock().unwrap().remove(&run.id);
    close_questions(true);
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
