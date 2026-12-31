use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use tokio::time::{sleep, timeout};

use crate::agent::{self, Handlers, Spawn};
use crate::azure::Scope;
use crate::branch;
use crate::farmhands::{Farmhand, Request, held_by};
use crate::inbox::{self, Asker, NOW, RUN_FINISHED, SETUP_FAILED};
use crate::poll::{self, StartWrites, Tracker};
use crate::processes::{kill_tree, start_time};
use crate::projects::{
    AppState, EntryKind, Failure, Project, Settings, WorktreeEntry, folder_in, output_of, refuse,
    run_command, run_git_remote,
};
use crate::review::{Finding, Review, are_judged};
use crate::run_settings::RunSettings;
use crate::setup;
use crate::stages::{self, Reworking, Stage, Subject, Work};
use crate::stream::{CriterionResult, Event, Outcome, Status};
use crate::tracker_writes;
use crate::transcript::AgentFiles;
use crate::work_items::{Edit, READY_FOR_HUMAN, State as LocalState, WorkItem};

pub mod clip;
pub mod outside;
pub mod reply;
pub mod restart;
pub mod rework;
pub mod teardown;
mod undo;

use rework::Rework;
use undo::{
    Begun, Cut, Leftover, end_leftover_git, may_hold_work, not_ours, take_back, take_back_cut_off,
};

/// The prompt of an agent that goes on in the session of the one before.
pub const CONTINUE: &str = "Continue. If a question of yours got no answer, ask it again. A command that was cut off may have had its effect, so check before you repeat it.";

pub const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS runs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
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
        run_settings TEXT,
        port INTEGER,
        requested_at INTEGER,
        note TEXT,
        begun TEXT,
        teardown_asked INTEGER,
        removal TEXT,
        clip TEXT,
        seen_not_for_human INTEGER,
        stopped_by TEXT,
        rework TEXT
    );
    CREATE TABLE IF NOT EXISTS agents (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        run_id INTEGER NOT NULL,
        stage TEXT NOT NULL,
        session_id TEXT NOT NULL,
        pid INTEGER,
        pid_started TEXT,
        farmhand INTEGER,
        asking INTEGER,
        interrupted INTEGER,
        unread_prompt TEXT,
        place INTEGER NOT NULL DEFAULT 0
    );";

pub const AGENTS_BY_RUN: &str = "CREATE INDEX IF NOT EXISTS agents_by_run ON agents (run_id);";

/// A work item number means another work item under another Tracker URL, so a run belongs to the
/// URL it started under. Runs once every run has the column: a file from before it gets it late.
pub const RUNS_BY_TRACKER: &str = "
    UPDATE runs SET tracker_url = (SELECT tracker_url FROM projects WHERE id = project_id)
        WHERE tracker_url IS NULL;
    DROP INDEX IF EXISTS one_unfinished_run;
    CREATE UNIQUE INDEX IF NOT EXISTS one_unfinished_run_per_tracker
        ON runs (project_id, tracker_url, work_item) WHERE state NOT IN ('stopped', 'finished');";

/// Runs at each pause, and at the start for a file in which paused runs still have theirs.
pub const PAUSED_HOLD_NO_FARMHAND: &str = "UPDATE agents SET farmhand = NULL
    WHERE run_id IN (SELECT id FROM runs WHERE state = 'paused')";

/// Narrows the runs of project `?1` to those of the Tracker URL it has now.
const OF_ITS_TRACKER: &str = "tracker_url = (SELECT tracker_url FROM projects WHERE id = ?1)";

/// A run start whose tracker writes are still on their way.
#[derive(Clone, Copy)]
pub struct Planting {
    /// Stored as waiting until the writes are done, so that a restart finds what it began.
    run: i64,
    farmhand: i64,
    /// Where the work item shows as pending.
    pub state: LocalState,
    /// From the seed bag, so the farmhand fetches the seed first.
    planted: bool,
}

impl Planting {
    fn on(run: i64, farmhand: &Farmhand, stage: Stage, planted: bool) -> Planting {
        Planting {
            run,
            farmhand: farmhand.number,
            state: stage.work_item_state(),
            planted,
        }
    }
}

enum Planted {
    Now(Planting, Farmhand),
    /// With the id of the waiting run.
    InLine(i64, oneshot::Receiver<Farmhand>),
}

struct Start {
    stage: Stage,
    settings: RunSettings,
    rework: Option<Rework>,
}

/// A setup or a teardown beside a run that is paused or over. The stored run keeps its state, so a
/// restart in the middle finds it as it was.
#[derive(Clone, Copy)]
pub struct Chore {
    run: i64,
    stage: Stage,
    /// `None` for a teardown that needs neither a script nor a skill, or that did not begin yet.
    agent: Option<i64>,
}

impl Chore {
    pub fn doing(self) -> &'static str {
        if self.stage == Stage::Teardown {
            "torn down"
        } else {
            "set up again"
        }
    }

    fn in_the_way(self) -> Failure {
        let doing = self.doing();
        let message =
            format!("The worktree of this work item is being {doing}. Wait for it to end");
        refuse(StatusCode::CONFLICT, message)
    }
}

/// A run with the latest agents of its stage.
struct Run {
    id: i64,
    stage: Stage,
    settings: RunSettings,
    rework: Option<Rework>,
    /// `None` for a triage run.
    branch: Option<String>,
    port: Option<i64>,
    /// With the tracker and the settings that the run started with.
    project: Project,
    tracker: Tracker,
    number: i64,
    claimed: bool,
    worktree: PathBuf,
    /// By place. Only a parallel stage has more than one, and never none.
    agents: Vec<Agent>,
}

struct Agent {
    id: i64,
    session_id: String,
    /// `None` for the agent of a chore, and for one that has to wait in the line first.
    farmhand: Option<i64>,
}

/// What the agent at a place of the run's stage is told.
struct Turn {
    place: usize,
    prompt: String,
    resume: bool,
}

/// An agent that a paused run needs again.
struct Again {
    place: usize,
    /// In the session of the one before.
    resume: bool,
    /// The prompt that the one before never got to.
    unread: Option<String>,
}

impl Run {
    fn asker(&self, agent: i64) -> Asker<'static> {
        Asker {
            project: self.project.id,
            work_item: self.number,
            run: self.id,
            stage: self.stage.name(),
            agent,
        }
    }

    /// The project's own script or skill for a chore.
    fn entry(&self, stage: Stage, kind: EntryKind) -> Option<&WorktreeEntry> {
        let settings = &self.project.settings;
        let entry = match stage {
            Stage::Setup => &settings.worktree_setup,
            Stage::Teardown => &settings.worktree_teardown,
            _ => &None,
        };
        entry.as_ref().filter(|e| e.kind == kind)
    }

    fn of(&self) -> (i64, i64) {
        (self.project.id, self.number)
    }

    /// For an agent that fetches no seed.
    fn request(&self, started: bool) -> Request {
        Request {
            of: self.of(),
            run: self.id,
            started,
            planted: false,
        }
    }

    /// Whether the project's own setup or teardown is an agent, and not a script.
    fn needs_farmhand(&self, chore: Stage) -> bool {
        self.entry(chore, EntryKind::Skill).is_some()
    }

    fn skill(&self) -> Option<&str> {
        if self.stage.is_browser_check() {
            return self.project.settings.browser_skill.as_deref();
        }
        let entry = self.entry(self.stage, EntryKind::Skill);
        self.stage.skill().or(entry.map(|e| e.name.as_str()))
    }

    /// Where its agents start, and the folders that they load besides. A setup and a teardown are work
    /// on the whole worktree, so they start at its root.
    fn directories(&self) -> Result<(PathBuf, Vec<PathBuf>), String> {
        if self.stage.is_chore() {
            return Ok((self.worktree.clone(), vec![]));
        }
        let find = |folder: &String| {
            folder_in(&self.worktree, folder).map_err(|e| {
                format!("{e}, the worktree of this run. Put it right and retry the stage, or stop the run and start a new one with other folders.")
            })
        };
        let RunSettings {
            start_directory,
            added_directories,
            ..
        } = &self.settings;
        let start = start_directory.as_ref().map(find).transpose()?;
        let added = added_directories
            .iter()
            .map(find)
            .collect::<Result<_, _>>()?;
        Ok((start.unwrap_or_else(|| self.worktree.clone()), added))
    }
}

#[derive(Clone)]
enum Stop {
    ByDev,
    Outside(Edit),
}

/// A Pause or a Stop of a run with a live agent.
pub struct Halt {
    /// `None` is a Pause.
    stop: Option<Stop>,
    /// Gets the result once every agent has ended and the run is stored.
    done: oneshot::Sender<Result<(), String>>,
}

/// What a script or a skill of the project runs with.
struct OwnChore {
    /// End it early.
    commands: mpsc::UnboundedReceiver<Halt>,
    /// `None` for a script. The stored agent does not have it, since a run that is retried must not
    /// count it.
    farmhand: Option<Farmhand>,
}

/// A run as the detail pane lists it, with its latest agent.
#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ListedRun {
    id: i64,
    stage: String,
    state: String,
    /// By the dev's Pause or Stop, so a paused run goes on with Resume, not with Retry stage.
    interrupted: bool,
    last_event_at: Option<u64>,
    /// Where the app of its worktree runs. `None` without a worktree setup, which starts the app,
    /// and once a later run has the worktree or the folder is gone.
    port: Option<i64>,
    /// Those the run has reached, in order.
    stages: Vec<ReachedStage>,
    reviewers: usize,
    browser_checks: bool,
    rework: bool,
    /// What no agent has read yet, the oldest first.
    feedback: Vec<String>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
struct ReachedStage {
    stage: String,
    /// The latest one at each place.
    agents: Vec<i64>,
}

impl AppState {
    fn is_from_the_seed_bag(&self, (project, number): (i64, i64)) -> bool {
        let polls = self.polls.lock().unwrap();
        !polls.get(&project).is_some_and(|p| p.has_plot(number))
    }

    /// Stores a waiting run, and marks the work item as planting when a farmhand is free.
    fn plant(
        self: &Arc<Self>,
        of: (i64, i64),
        start: &Start,
    ) -> Result<(Project, Planted), Failure> {
        let number = of.1;
        let planted = self.is_from_the_seed_bag(of);
        let polls = self.polls.lock().unwrap();
        let mut planting = self.planting.lock().unwrap();
        // With the lock held, since a save can give the project another clone until the run is in there.
        let project = project_to_plant(self, of.0, &start.settings)?;
        start.settings.check_directories(&project.settings)?;
        self.check_not_removing(project.id)?;
        if let Some(chore) = self.chores.lock().unwrap().get(&of) {
            return Err(chore.in_the_way());
        }
        if planting.contains_key(&of) || self.unfinished_runs(project.id).contains_key(&number) {
            let message = format!("#{number} already has an unfinished run");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        let holds = self.holds(&polls);
        holds.check(of.0, number)?;
        // Here too, so that a click with no free farmhand gets no place in the line.
        poll::check_guess(&polls, &holds, of)?;
        let is_same = |(p, n): &(i64, i64)| *n == number && holds.share_a_tracker(of.0, *p);
        if self.moving.lock().unwrap().keys().any(is_same) {
            let message = format!("#{number} is being moved");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        let insert = format!(
            "INSERT INTO runs
                (project_id, work_item, stage, state, claimed, tracker_url, run_settings, rework,
                 requested_at)
             VALUES (?1, ?2, ?3, 'waiting', 0, ?4, ?5, ?6, {NOW})"
        );
        let settings = json!(start.settings).to_string();
        let rework = start.rework.as_ref().map(|r| json!(r).to_string());
        let (stage, tracker_url) = (start.stage.name(), &project.tracker_url);
        let db = self.db.lock().unwrap();
        db.execute(
            &insert,
            params![project.id, number, stage, tracker_url, settings, rework],
        )
        .map_err(not_stored)?;
        let run = db.last_insert_rowid();
        drop(db);
        let mut asked = self.ask_for_farmhand(Request {
            of,
            run,
            started: false,
            planted,
        });
        let Ok(farmhand) = asked.try_recv() else {
            return Ok((project, Planted::InLine(run, asked)));
        };
        let taken = Planting::on(run, &farmhand, start.stage, planted);
        planting.insert(of, taken);
        Ok((project, Planted::Now(taken, farmhand)))
    }

    /// Marks the work item of a waiting run as planting. `None` once the dev un-planted it.
    fn plant_waiting(
        &self,
        of: (i64, i64),
        run: i64,
        stage: Stage,
        farmhand: &Farmhand,
    ) -> Option<Planting> {
        let planted = self.is_from_the_seed_bag(of);
        let mut planting = self.planting.lock().unwrap();
        let waits = "SELECT 1 FROM runs WHERE id = ?1 AND state = 'waiting'";
        self.rows(waits, [run], |_| Ok(())).pop()?;
        let taken = Planting::on(run, farmhand, stage, planted);
        planting.insert(of, taken);
        Some(taken)
    }

    /// Ends a waiting Plant and returns its project. `None` when the run is no such one. An error
    /// leaves it waiting.
    async fn un_plant(&self, run: i64) -> Result<Option<i64>, Failure> {
        let _turn = self.turn.lock().await;
        let waiting = "SELECT project_id, work_item FROM runs WHERE id = ?1 AND state = 'waiting'
                AND NOT EXISTS (SELECT 1 FROM agents WHERE run_id = ?1)";
        let of = self.rows(waiting, [run], |r| Ok((r.get(0)?, r.get(1)?)));
        let Some(of) = of.first() else {
            return Ok(None);
        };
        if self.planting.lock().unwrap().contains_key(of) {
            let message = "The run is starting. Stop it once it has started";
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        let taken_back = take_back_cut_off(self, run, false).await;
        taken_back.map_err(|e| refuse(StatusCode::BAD_GATEWAY, e))?;
        let stop = "UPDATE runs SET state = 'stopped' WHERE id = ?1";
        let stopped = self.db.lock().unwrap().execute(stop, [run]);
        stopped.map_err(not_stored)?;
        self.leave_line(run);
        Ok(Some(of.0))
    }

    /// Puts a paused run in the line. The receiver has the farmhand already when one is free.
    fn queue_retry(
        self: &Arc<Self>,
        run: &Run,
        note: &str,
    ) -> Result<oneshot::Receiver<Farmhand>, Failure> {
        self.check_not_others(run.project.id, run.number)?;
        // Held to the end, so that a Pause or a Stop finds the run in the line or not waiting at all.
        let _planting = self.planting.lock().unwrap();
        if let Some(chore) = self.chores.lock().unwrap().get(&run.of()) {
            return Err(chore.in_the_way());
        }
        let wait = format!(
            "UPDATE runs SET state = 'waiting', note = ?2, requested_at = {NOW}
             WHERE id = ?1 AND state = 'paused'"
        );
        let waits = self
            .db
            .lock()
            .unwrap()
            .execute(&wait, params![run.id, note]);
        if waits.map_err(not_stored)? == 0 {
            return Err(not_now());
        }
        Ok(self.ask_for_farmhand(run.request(true)))
    }

    /// Ends a waiting Plant that could not start. The Notice says why.
    fn end_unstarted(&self, (project, number): (i64, i64), run: i64, (_, Json(e)): &Failure) {
        let why = e["error"].as_str().unwrap_or_default();
        let db = self.db.lock().unwrap();
        let stop = "UPDATE runs SET state = 'stopped' WHERE id = ?1";
        let stored = db
            .execute(stop, [run])
            .and_then(|_| inbox::insert_not_started_notice(&db, project, number, why));
        if let Err(e) = stored {
            eprintln!("could not store the end of run {run}: {e}");
        }
    }

    /// For a Plant that never waited: its caller gets the error, so nothing of it stays.
    fn drop_unstarted(&self, run: i64) {
        let drop = "DELETE FROM runs WHERE id = ?1";
        if let Err(e) = self.db.lock().unwrap().execute(drop, [run]) {
            eprintln!("could not delete run {run}, which did not start: {e}");
        }
    }

    /// `false` when the run does not wait with a Resume or a Retry stage. A waiting Plant has no agent
    /// yet, so it is never a `Run`.
    fn pause_waiting(&self, run: &Run) -> rusqlite::Result<bool> {
        let _planting = self.planting.lock().unwrap();
        let pause = "UPDATE runs SET state = 'paused' WHERE id = ?1 AND state = 'waiting'";
        let paused = self.db.lock().unwrap().execute(pause, [run.id])? == 1;
        if paused {
            self.leave_line(run.id);
        }
        Ok(paused)
    }

    /// Turns `run` into its new setup, with what ends that one early.
    fn start_setup(self: &Arc<Self>, run: &mut Run) -> Result<OwnChore, Failure> {
        let refused = |message: &str| refuse(StatusCode::CONFLICT, message);
        self.check_not_others(run.project.id, run.number)?;
        if run.port.is_none() || run.project.settings.worktree_setup.is_none() {
            return Err(refused("The worktree of this run has no setup"));
        }
        let last = self.last_working_run(run.project.id, run.number);
        if last.is_none_or(|last| last.id != run.id) {
            return Err(refused("A later run has the worktree now"));
        }
        let of = run.of();
        let planting = self.planting.lock().unwrap();
        let mut chores = self.chores.lock().unwrap();
        self.check_not_removing(run.project.id)?;
        if let Some(chore) = chores.get(&of) {
            return Err(chore.in_the_way());
        }
        let sql = "SELECT r.state = 'paused', EXISTS (SELECT 1 FROM runs o
                WHERE o.project_id = r.project_id AND o.tracker_url = r.tracker_url
                    AND o.work_item = r.work_item AND o.state NOT IN ('stopped', 'finished')
                    AND (o.id != r.id OR o.state != 'paused'))
             FROM runs r WHERE r.id = ?1";
        let (paused, at_work): (bool, bool) = self
            .db
            .lock()
            .unwrap()
            .query_row(sql, [run.id], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(not_stored)?;
        if at_work || planting.contains_key(&of) {
            return Err(refused("A run of this work item is at work"));
        }
        if paused && run.stage == Stage::Setup {
            return Err(refused("Retry stage runs the setup of this run"));
        }
        let farmhand = if run.needs_farmhand(Stage::Setup) {
            let mut farmhand = self.ask_for_farmhand(run.request(false));
            let all_busy = |_| {
                let limit = self.farmhand_limit();
                refused(&format!("all {limit} farmhands are busy"))
            };
            Some(farmhand.try_recv().map_err(all_busy)?)
        } else {
            None
        };
        self.start_chore(&mut chores, run, Stage::Setup, farmhand)
            .map_err(not_stored)
    }

    /// Turns `run` into its new setup or teardown.
    fn start_chore(
        &self,
        chores: &mut BTreeMap<(i64, i64), Chore>,
        run: &mut Run,
        stage: Stage,
        farmhand: Option<Farmhand>,
    ) -> rusqlite::Result<OwnChore> {
        let (session_id, id) = {
            let db = self.db.lock().unwrap();
            let session_id = new_uuid(&db)?;
            add_agent(&db, run.id, stage, 0, &session_id, None)?;
            (session_id, db.last_insert_rowid())
        };
        run.stage = stage;
        run.agents = vec![Agent {
            id,
            session_id,
            farmhand: None,
        }];
        let chore = Chore {
            run: run.id,
            stage,
            agent: Some(id),
        };
        chores.insert(run.of(), chore);
        let (sender, commands) = mpsc::unbounded_channel();
        self.halts.lock().unwrap().insert(run.id, sender);
        Ok(OwnChore { commands, farmhand })
    }

    fn end_chore(&self, run: &Run) {
        self.mark_teardown(run.id, false);
        self.chores.lock().unwrap().remove(&run.of());
        poll::refresh(self, run.project.id);
    }

    /// By work item number, each with the local state it gives. A waiting Plant gives none.
    pub fn unfinished_runs(&self, project_id: i64) -> BTreeMap<i64, Option<LocalState>> {
        self.rows(
            &format!(
                "SELECT work_item, stage, state != 'waiting'
                    OR EXISTS (SELECT 1 FROM agents a WHERE a.run_id = runs.id)
                 FROM runs WHERE project_id = ?1 AND state NOT IN ('stopped', 'finished')
                    AND {OF_ITS_TRACKER}"
            ),
            [project_id],
            |r| {
                let state = stage_in(r, 1)?.work_item_state();
                Ok((r.get(0)?, r.get::<_, bool>(2)?.then_some(state)))
            },
        )
        .into_iter()
        .collect()
    }

    /// Every run of the project by work item number, the newest first. Without a Plant that is starting:
    /// it waits for no farmhand any more, and it cannot be un-planted.
    pub fn listed_runs(
        &self,
        project_id: i64,
        worktrees: &BTreeSet<i64>,
    ) -> BTreeMap<i64, Vec<ListedRun>> {
        let reached = self.rows(
            "SELECT a.run_id, a.stage, MAX(a.id) FROM agents a JOIN runs r ON r.id = a.run_id
             WHERE r.project_id = ?1 GROUP BY a.run_id, a.stage, a.place ORDER BY MIN(a.id)",
            [project_id],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get(2)?)),
        );
        let mut stages: BTreeMap<i64, Vec<ReachedStage>> = BTreeMap::new();
        for (run, stage, agent) in reached {
            let stages = stages.entry(run).or_default();
            match stages.iter_mut().find(|reached| reached.stage == stage) {
                Some(reached) => reached.agents.push(agent),
                None => stages.push(ReachedStage {
                    stage,
                    agents: vec![agent],
                }),
            }
        }
        // Held to the end, so that none begins to start before its row is read.
        let planting = self.planting.lock().unwrap();
        let chores = self.chores.lock().unwrap().clone();
        let in_line = self.numbers_in_line(project_id);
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
                "SELECT r.work_item, r.id, r.stage, r.state,
                    EXISTS (SELECT 1 FROM agents i WHERE i.run_id = r.id AND i.stage = r.stage
                        AND i.interrupted IS NOT NULL
                        AND i.id = (SELECT MAX(l.id) FROM agents l WHERE l.run_id = i.run_id
                            AND l.stage = i.stage AND l.place = i.place)),
                    CASE WHEN json_extract(r.settings, '$.worktreeSetup') IS NOT NULL
                        AND r.id = (SELECT MAX(w.id) FROM runs w
                            WHERE w.project_id = r.project_id AND w.tracker_url = r.tracker_url
                                AND w.work_item = r.work_item AND w.branch IS NOT NULL)
                        THEN r.port END, r.run_settings,
                    r.state = 'running' AND NOT EXISTS (SELECT 1 FROM agents h
                        WHERE h.run_id = r.id AND h.farmhand IS NOT NULL),
                    r.rework IS NOT NULL
                 FROM runs r WHERE r.project_id = ?1 AND r.{OF_ITS_TRACKER} ORDER BY r.id DESC"
            ),
            [project_id],
            |r| {
                let (work_item, id) = (r.get(0)?, r.get(1)?);
                let mut with_agent = chores.values().filter(|chore| chore.agent.is_some());
                let (stage, state) = match with_agent.find(|chore| chore.run == id) {
                    Some(chore) => (chore.stage.name().into(), "running".into()),
                    // The next stage of a run waits too while more than the limit are at work.
                    None if r.get(7)? && in_line.contains(&work_item) => {
                        (r.get(2)?, "waiting".into())
                    }
                    None => (r.get(2)?, r.get(3)?),
                };
                let port: Option<i64> = r.get(5)?;
                let stages = stages.remove(&id).unwrap_or_default();
                let at_stage = stages.iter().find(|reached| reached.stage == stage);
                let agents = at_stage.iter().flat_map(|reached| &reached.agents);
                let settings = RunSettings::stored(r.get(6)?);
                let last_events = agents
                    .filter_map(|agent| AgentFiles::of(self, id, *agent).last_event_at().ok());
                let run = ListedRun {
                    id,
                    state,
                    interrupted: r.get(4)?,
                    last_event_at: last_events.max(),
                    port: port.filter(|_| worktrees.contains(&work_item)),
                    reviewers: settings.reviewer_count(),
                    browser_checks: settings.browser_checks(),
                    rework: r.get(8)?,
                    stage,
                    stages,
                    feedback: feedback.remove(&id).unwrap_or_default(),
                };
                Ok((work_item, run))
            },
        );
        let mut runs: BTreeMap<i64, Vec<ListedRun>> = BTreeMap::new();
        for (work_item, run) in rows {
            let starting = planting.get(&(project_id, work_item));
            if run.state == "waiting" && starting.is_some_and(|p| p.run == run.id) {
                continue;
            }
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

    /// Every agent with its run, which is never without one. A `number` narrows them to that work item.
    pub fn agents_of(&self, project_id: i64, number: Option<i64>) -> Vec<(i64, i64)> {
        self.rows(
            &format!(
                "SELECT r.id, a.id FROM runs r JOIN agents a ON a.run_id = r.id
                 WHERE r.project_id = ?1
                    AND (?2 IS NULL OR r.work_item = ?2 AND r.{OF_ITS_TRACKER})"
            ),
            params![project_id, number],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
    }

    /// The agents that worked at the same place of the run's stage before this one, the oldest first.
    pub fn earlier_agents(&self, agent: i64) -> Vec<i64> {
        self.rows(
            "SELECT e.id FROM agents a JOIN agents e ON e.run_id = a.run_id
                AND e.stage = a.stage AND e.place = a.place AND e.id < a.id
             WHERE a.id = ?1 ORDER BY e.id",
            [agent],
            |r| r.get(0),
        )
    }

    /// Free now, and no other worktree's: the app of a kept one may be down for the moment.
    fn free_port(&self) -> Result<i64, String> {
        let taken = "SELECT port FROM runs WHERE port IS NOT NULL";
        let taken: Vec<i64> = self.rows(taken, [], |r| r.get(0));
        loop {
            let port = std::net::TcpListener::bind(("127.0.0.1", 0))
                .and_then(|listener| listener.local_addr())
                .map_err(|e| format!("could not find a free port: {e}"))?
                .port();
            if !taken.contains(&port.into()) {
                return Ok(port.into());
            }
        }
    }

    /// Stores the run with its first agent, before the spawn, so the session id is known even if
    /// the process dies at once. `work` is the branch and the port of a working run. It takes the place
    /// of the waiting run.
    fn add_run(
        &self,
        project: &Project,
        item: &WorkItem,
        start: &Start,
        work: Option<&(String, i64)>,
        claimed: bool,
        planting: Planting,
    ) -> rusqlite::Result<i64> {
        let Start {
            stage,
            settings,
            rework,
        } = start;
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM runs WHERE id = ?1", [planting.run])?;
        tx.execute(
            "INSERT INTO runs (project_id, work_item, stage, state, claimed, tracker_url,
                branch, settings, planted, repo_url, run_settings, port, id,
                seen_not_for_human, rework)
             VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
            params![
                project.id,
                item.number,
                stage.name(),
                claimed,
                project.tracker_url,
                work.map(|(branch, _)| branch),
                json!(project.settings).to_string(),
                planting.planted,
                project.repo_url,
                json!(settings).to_string(),
                work.map(|(_, port)| port),
                planting.run,
                !item.has_label(READY_FOR_HUMAN),
                rework.as_ref().map(|rework| json!(rework).to_string()),
            ],
        )?;
        let run = tx.last_insert_rowid();
        let session_id = new_uuid(&tx)?;
        add_agent(&tx, run, *stage, 0, &session_id, Some(planting.farmhand))?;
        tx.commit()?;
        Ok(run)
    }

    /// Hands the run on to the fresh agents of `stage`. One goes on with a farmhand of the run, unless
    /// a lower limit has to be reached first, and the others have to ask for theirs.
    fn enter_stage(self: &Arc<Self>, run: &Run, stage: Stage) -> Result<Run, String> {
        clip::leave(self, run);
        let agents = match stage {
            Stage::Review => run.settings.reviewer_count(),
            _ => 1,
        };
        let (busy, limit) = (self.busy_farmhands().len(), self.farmhand_limit());
        let stored = || {
            let mut db = self.db.lock().unwrap();
            let tx = db.transaction()?;
            let mut done_with = held_by(&tx, run.id)?;
            let others = busy as i64 - done_with.len() as i64;
            let keeps_one = !done_with.is_empty() && others < limit;
            let kept = keeps_one.then(|| done_with.remove(0));
            tx.execute(
                "UPDATE runs SET stage = ?1 WHERE id = ?2",
                params![stage.name(), run.id],
            )?;
            tx.execute(
                "UPDATE agents SET farmhand = NULL WHERE run_id = ?1 AND farmhand IS NOT ?2",
                params![run.id, kept],
            )?;
            for place in 0..agents {
                let session_id = new_uuid(&tx)?;
                let farmhand = kept.filter(|_| place == 0);
                add_agent(&tx, run.id, stage, place, &session_id, farmhand)?;
            }
            tx.commit()?;
            Ok(done_with)
        };
        let done_with = stored()
            .map_err(|e: rusqlite::Error| format!("could not store the next stage: {e}"))?;
        self.free(done_with);
        self.run(run.id)
            .ok_or_else(|| "could not read the stored run".into())
    }

    fn give_farmhand(&self, agent: i64, farmhand: &Farmhand) -> rusqlite::Result<i64> {
        let sql = "UPDATE agents SET farmhand = ?1 WHERE id = ?2";
        let db = self.db.lock().unwrap();
        db.execute(sql, params![farmhand.number, agent])?;
        Ok(farmhand.number)
    }

    /// Frees the farmhand of a reviewer that ended. The earlier stages of the run can name it too.
    fn take_farmhand_from(self: &Arc<Self>, run: i64, farmhand: i64) -> rusqlite::Result<()> {
        let let_go = "UPDATE agents SET farmhand = NULL WHERE run_id = ?1 AND farmhand = ?2";
        let stored = self.db.lock().unwrap().execute(let_go, [run, farmhand]);
        stored?;
        self.free([farmhand]);
        Ok(())
    }

    fn outcome_of(&self, run: i64, agent: i64) -> Option<Outcome> {
        let outcome = std::fs::read(AgentFiles::of(self, run, agent).outcome);
        serde_json::from_slice(&outcome.ok()?).ok()
    }

    /// The outcome of the last stage before the one the run is in, Review and Judge left out.
    fn previous_outcome(&self, run: &Run) -> Option<Outcome> {
        if run.stage.is_chore() {
            return None;
        }
        let agent = self.db.lock().unwrap().query_row(
            "SELECT id FROM agents WHERE run_id = ?1
                AND stage NOT IN (?2, 'setup', 'review', 'judge') ORDER BY id DESC LIMIT 1",
            params![run.id, run.stage.name()],
            |r| r.get(0),
        );
        self.outcome_of(run.id, agent.ok()?)
    }

    /// Read from the outcome files, which hold the parked findings too.
    fn review_of(&self, run: &Run) -> Review {
        let outcomes = |stage: Stage| -> Vec<Option<Outcome>> {
            let latest = self.latest_agents(run.id, stage).into_iter();
            latest
                .map(|agent| self.outcome_of(run.id, agent.id))
                .collect()
        };
        let reviews = outcomes(Stage::Review);
        let left = reviews.iter().flatten();
        let done = left.filter(|o| o.status == Status::Done).count();
        let findings = |outcomes: Vec<Option<Outcome>>| -> Vec<Finding> {
            let outcomes = outcomes.into_iter().flatten();
            outcomes.flat_map(|outcome| outcome.findings).collect()
        };
        let fixes = self.outcomes_of(run.id, Stage::Fix);
        Review {
            reviewers: run.settings.reviewer_count(),
            failed: reviews.len() - done,
            found: findings(reviews),
            judged: findings(outcomes(Stage::Judge)),
            fixes: fixes.flat_map(|outcome| outcome.fixes).collect(),
        }
    }

    fn criteria_of(&self, run: &Run) -> Option<Vec<CriterionResult>> {
        run.settings.browser_checks().then(|| {
            let last = self.latest_agents(run.id, Stage::FinalBrowserCheck).pop();
            let outcome = last.and_then(|agent| self.outcome_of(run.id, agent.id));
            outcome.map(|o| o.criteria).unwrap_or_default()
        })
    }

    fn latest_agents(&self, run: i64, stage: Stage) -> Vec<Agent> {
        self.rows(
            "SELECT MAX(id), session_id, farmhand FROM agents WHERE run_id = ?1 AND stage = ?2
             GROUP BY place ORDER BY place",
            params![run, stage.name()],
            |r| {
                Ok(Agent {
                    id: r.get(0)?,
                    session_id: r.get(1)?,
                    farmhand: r.get(2)?,
                })
            },
        )
    }

    fn run(&self, id: i64) -> Option<Run> {
        type Row = (i64, String, i64, bool);
        type OfTheRun = (
            Stage,
            Option<String>,
            Option<String>,
            Option<String>,
            Option<i64>,
            Option<String>,
        );
        type RepoUrl = Option<String>;
        let row: rusqlite::Result<(Row, OfTheRun, RepoUrl)> = self.db.lock().unwrap().query_row(
            "SELECT project_id, tracker_url, work_item, claimed, stage, branch, settings,
                run_settings, port, rework, repo_url
             FROM runs WHERE id = ?1",
            [id],
            |r| {
                let row = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
                let stage = stage_in(r, 4)?;
                let (branch, settings, run_settings) = (r.get(5)?, r.get(6)?, r.get(7)?);
                let of_the_run = (stage, branch, settings, run_settings, r.get(8)?, r.get(9)?);
                Ok((row, of_the_run, r.get(10)?))
            },
        );
        let (row, of_the_run, repo_url) = row.ok()?;
        let (stage, branch, settings, run_settings, port, rework) = of_the_run;
        let (project, tracker_url, number, claimed) = row;
        let agents = self.latest_agents(id, stage);
        if agents.is_empty() {
            return None;
        }
        let mut project = self.project(project)?;
        // The run stays with the tracker it started under, whatever the project reads now.
        project.tracker_url = tracker_url;
        // It reads its one work item by number, so the present scope must not get in the way.
        project.scope = Scope::default();
        project.settings = Settings::stored(settings);
        // A run from before this column has none.
        project.repo_url = repo_url.unwrap_or(project.repo_url);
        let tracker = Tracker::of(&project)?;
        let worktree = worktree_of(
            self,
            &project.clone_path,
            project.id,
            &tracker,
            number,
            stage,
        );
        Some(Run {
            id,
            stage,
            settings: RunSettings::stored(run_settings),
            rework: Rework::stored(rework),
            branch,
            port,
            worktree,
            tracker,
            project,
            number,
            claimed,
            agents,
        })
    }

    fn continues_a_run(&self, run: &Run) -> bool {
        let earlier = "SELECT 1 FROM runs WHERE project_id = ?1 AND branch = ?2 AND id < ?3";
        let of_run = params![run.project.id, run.branch, run.id];
        !self.rows(earlier, of_run, |_| Ok(())).is_empty()
    }

    /// It knows the branch, the port and the setup of the work item's worktree.
    fn last_working_run(&self, project_id: i64, number: i64) -> Option<Run> {
        let last = format!(
            "SELECT id FROM runs WHERE project_id = ?1 AND work_item = ?2 AND branch IS NOT NULL
                AND {OF_ITS_TRACKER} ORDER BY id DESC LIMIT 1"
        );
        let last = self.rows(&last, [project_id, number], |r| r.get(0));
        self.run(*last.first()?)
    }

    /// The places of the run's stage that a Resume or a Retry stage works on again.
    fn unfinished(&self, run: &Run) -> Vec<usize> {
        let every = 0..run.agents.len();
        let is_done = |place: &usize| {
            let outcome = self.outcome_of(run.id, run.agents[*place].id);
            outcome.is_some_and(|outcome| outcome.status == Status::Done)
        };
        let left: Vec<_> = every.clone().filter(|place| !is_done(place)).collect();
        // The run can also be paused because its next stage could not be stored.
        if left.is_empty() {
            every.collect()
        } else {
            left
        }
    }

    /// Gives a waiting run its next agents and the dev's note. The first one has `farmhand`, and the
    /// others have to ask for theirs. `None` once the dev paused or stopped the run.
    fn start_retry(
        &self,
        run: &Run,
        farmhand: &Farmhand,
    ) -> rusqlite::Result<Option<(Vec<Again>, String)>> {
        let unfinished = self.unfinished(run);
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let take = "UPDATE runs SET state = 'running' WHERE id = ?1 AND state = 'waiting'
             RETURNING COALESCE(note, '')";
        let note = tx.query_row(take, [run.id], |r| r.get(0)).optional()?;
        let Some(note) = note else {
            return Ok(None);
        };
        let mut farmhand = Some(farmhand.number);
        let mut started = vec![];
        for place in unfinished {
            let before = &run.agents[place];
            // An agent that was interrupted or asking had not failed. A session holds something
            // once one of its agents began, and an agent shares it only with those it resumed.
            let sql =
                "SELECT asking IS NOT NULL OR interrupted IS NOT NULL AND unread_prompt IS NULL
                    OR unread_prompt IS NOT NULL AND EXISTS (SELECT 1 FROM agents e
                        WHERE e.session_id = a.session_id AND e.id < a.id), unread_prompt
                 FROM agents a WHERE id = ?1";
            let (resume, unread): (bool, Option<String>) =
                tx.query_row(sql, [before.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            let resume = resume && run.stage != Stage::Setup;
            let session_id = if resume {
                before.session_id.clone()
            } else {
                new_uuid(&tx)?
            };
            add_agent(&tx, run.id, run.stage, place, &session_id, farmhand.take())?;
            started.push(Again {
                place,
                resume,
                unread,
            });
        }
        // These farmhands fetch no seed.
        tx.execute("UPDATE runs SET planted = 0 WHERE id = ?1", [run.id])?;
        inbox::delete_notices_of(&tx, run.id)?;
        tx.commit()?;
        Ok(Some((started, note)))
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
    fn pause_run(
        self: &Arc<Self>,
        run: &Run,
        notice: Option<(&str, &str)>,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let held = held_by(&tx, run.id)?;
        tx.execute("UPDATE runs SET state = 'paused' WHERE id = ?1", [run.id])?;
        tx.execute(PAUSED_HOLD_NO_FARMHAND, [])?;
        if let Some((reason, body)) = notice {
            // A Stop that a restart cut off leaves the Notice of the pause before it.
            inbox::delete_notices_of(&tx, run.id)?;
            let asker = run.asker(run.agents[0].id);
            inbox::insert_notice(&tx, &asker, reason, body)?;
        }
        tx.commit()?;
        drop(db);
        self.free(held);
        Ok(())
    }

    /// `state` is stopped or finished. `notice` is its reason and body.
    fn end_run(
        self: &Arc<Self>,
        run: &Run,
        state: &str,
        notice: Option<(&str, &str)>,
    ) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let held = held_by(&tx, run.id)?;
        tx.execute(
            "UPDATE runs SET state = ?1 WHERE id = ?2",
            params![state, run.id],
        )?;
        inbox::delete_notices_of(&tx, run.id)?;
        if let Some((reason, body)) = notice {
            let asker = run.asker(run.agents[0].id);
            inbox::insert_notice(&tx, &asker, reason, body)?;
        }
        tx.commit()?;
        drop(db);
        self.free(held);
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
    place: usize,
    session_id: &str,
    farmhand: Option<i64>,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO agents (run_id, stage, place, session_id, farmhand)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![run, stage.name(), place as i64, session_id, farmhand],
    )?;
    Ok(())
}

pub fn new_uuid(db: &Connection) -> rusqlite::Result<String> {
    let hex: String = db.query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0))?;
    Ok(uuid_v4(&hex))
}

/// Relative to the clone. The dev's own worktrees and those of another factory can be there too.
const WORKTREES: &str = ".claude/worktrees";

/// By the real path of the clone, as git records it. With another name git does not know a worktree
/// whose folder is gone.
fn worktrees_in(clone_path: &str) -> PathBuf {
    let real = std::fs::canonicalize(clone_path);
    real.unwrap_or_else(|_| clone_path.into()).join(WORKTREES)
}

/// Names the repo too: a run outlives a change of its project's Tracker URL.
fn worktree_of(
    state: &AppState,
    clone_path: &str,
    project: i64,
    tracker: &Tracker,
    number: i64,
    stage: Stage,
) -> PathBuf {
    let tracker = tracker.slug();
    let kind = if stage == Stage::Triage {
        "triage"
    } else {
        "work"
    };
    let name = format!("{number}-{kind}-{}-{project}-{tracker}", state.factory_id);
    worktrees_in(clone_path).join(name)
}

impl AppState {
    /// Each folder that `worktree_of` named for the project, as a removal blocker. From the folders
    /// alone, so one of an earlier Tracker URL or of a triage counts too.
    pub fn worktree_folders(&self, project: i64) -> Vec<String> {
        let Some(clone_path) = self.project(project).map(|p| p.clone_path) else {
            return vec![];
        };
        let folders = std::fs::read_dir(worktrees_in(&clone_path));
        let of_project = format!("{}-{project}-", self.factory_id);
        let mut found: Vec<String> = folders
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|folder| {
                let name = folder.file_name().into_string().ok()?;
                let (number, rest) = name.split_once('-')?;
                let number: i64 = number.parse().ok()?;
                let rest = rest
                    .strip_prefix("work-")
                    .or_else(|| rest.strip_prefix("triage-"))?;
                rest.strip_prefix(&of_project)?;
                let path = folder.path();
                Some(format!(
                    "#{number} still has a worktree in {}",
                    path.display()
                ))
            })
            .collect();
        found.sort();
        found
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
    let args = [&["-C", clone_path], args].concat();
    run_command("git", &args).await.map(drop)
}

/// A `git worktree add` or `remove`, which can outlive the factory. Its stdin is the data folder, and so
/// is that of the checkout that it starts: `end_leftover_git` knows the gits of this factory by it.
async fn git_worktree(state: &AppState, clone_path: &str, args: &[&str]) -> Result<(), String> {
    let folder = &state.data_dir;
    let mark =
        File::open(folder).map_err(|e| format!("could not open {}: {e}", folder.display()))?;
    let mut git = Command::new("git");
    git.args(["-C", clone_path, "worktree"]).args(args);
    output_of("git", git.stdin(mark).output().await).map(drop)
}

/// A plain folder is none, also inside the clone: there the prefix is not empty, and a bare clone has
/// no top level.
async fn is_worktree(folder: &Path) -> bool {
    let folder = folder.to_string_lossy();
    let locate = ["rev-parse", "--show-prefix", "--show-toplevel"];
    let place = run_command("git", &[&["-C", &folder], &locate[..]].concat()).await;
    place.is_ok_and(|place| place.starts_with('\n'))
}

/// Through the clone's own exclude file, which no commit holds. Git names it, since a linked
/// worktree has it in the repository that it belongs to.
async fn ignore_worktrees(clone_path: &str) -> Result<(), String> {
    let find = ["-C", clone_path, "rev-parse", "--git-path", "info/exclude"];
    let file = run_command("git", &find).await?;
    let file = Path::new(clone_path).join(file.trim_end());
    add_ignore_rule(&file).map_err(|e| {
        let file = file.display();
        format!("could not make git ignore the worktrees in {file}: {e}")
    })
}

fn add_ignore_rule(file: &Path) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let mut options = File::options();
    let mut file = options.read(true).append(true).create(true).open(file)?;
    // Two runs can start at once, also of two factories. Not every file system has locks.
    let _ = file.lock();
    let mut rules = vec![];
    file.read_to_end(&mut rules)?;
    let rules = String::from_utf8_lossy(&rules);
    let is_ours = |rule: &str| [".claude", WORKTREES].contains(&rule.trim().trim_matches('/'));
    if rules.lines().any(is_ours) {
        return Ok(());
    }
    let is_whole = rules.is_empty() || rules.ends_with('\n');
    let end = if is_whole { "" } else { "\n" };
    file.write_all(format!("{end}{WORKTREES}/\n").as_bytes())
}

/// Detached with no `branch`. An `earlier` run's branch goes on from the clone, or else from the
/// remote. With neither, and for a first run, the branch starts at the remote's default branch.
/// `branch_exists` is for the clone. `make_folder` runs right before git fills the folder. After an
/// error the caller takes back what is there.
async fn cut_worktree(
    state: &AppState,
    clone_path: &str,
    worktree: &Path,
    branch: Option<&str>,
    branch_exists: bool,
    earlier: bool,
    make_folder: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    ignore_worktrees(clone_path).await?;
    let path = worktree.to_string_lossy();
    // Git may still have the old worktree on record. `add --force` would pass over that, but over
    // its refusal to check out one branch in two worktrees as well.
    let _ = git_worktree(state, clone_path, &[REMOVE, &[&path]].concat()).await;
    let mut source = "HEAD".to_string();
    if let Some(branch) = branch.filter(|_| earlier) {
        if branch_exists {
            make_folder()?;
            return git_worktree(state, clone_path, &["add", &path, branch]).await;
        }
        let on_remote = format!("refs/heads/{branch}");
        let list = ["ls-remote", "origin", &on_remote];
        if !run_git_remote(clone_path, &list).await?.is_empty() {
            source = on_remote;
        }
    }
    let head = rework::fetch(clone_path, worktree, &source).await?;
    let mut add = vec!["add"];
    match branch {
        Some(branch) => add.extend(["-b", branch]),
        None => add.push("--detach"),
    }
    add.extend([&*path, &head]);
    let added = match make_folder() {
        Ok(()) => git_worktree(state, clone_path, &add).await,
        not_made => not_made,
    };
    let _ = git(clone_path, &["update-ref", "-d", &head]).await;
    added
}

/// Twice, since git locks a worktree until its checkout is done.
const REMOVE: &[&str] = &["remove", "--force", "--force"];

async fn remove_worktree(state: &AppState, clone_path: &str, worktree: &Path) {
    let path = worktree.to_string_lossy();
    if let Err(e) = git_worktree(state, clone_path, &[REMOVE, &[&path]].concat()).await {
        eprintln!("could not remove {path}: {e}");
    }
}

pub async fn triage(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    Json(settings): Json<RunSettings>,
) -> Result<Json<Value>, Failure> {
    start_run(state, project_id, number, Stage::Triage, settings, None).await
}

pub async fn work(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    Json(settings): Json<RunSettings>,
) -> Result<Json<Value>, Failure> {
    start_run(state, project_id, number, Stage::Verify, settings, None).await
}

async fn start_run(
    state: Arc<AppState>,
    project_id: i64,
    number: i64,
    stage: Stage,
    settings: RunSettings,
    rework: Option<Rework>,
) -> Result<Json<Value>, Failure> {
    let start = Start {
        stage,
        settings,
        rework,
    };
    let of = (project_id, number);
    let (project, planted) = state.plant(of, &start)?;
    let (planting, farmhand) = match planted {
        Planted::Now(planting, farmhand) => (planting, farmhand),
        Planted::InLine(run, farmhand) => {
            poll::refresh(&state, project_id);
            tokio::spawn(start_from_line(
                state,
                run,
                of,
                project.tracker_url,
                start,
                farmhand,
            ));
            return Ok(Json(json!({"run": run})));
        }
    };
    // A task of its own: a closed browser tab must not cut the tracker writes in half.
    let starting = tokio::spawn(start_planted(
        state, project, number, start, planting, farmhand, false,
    ));
    let run = starting
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))?;
    Ok(Json(json!({"run": run})))
}

fn project_to_plant(state: &AppState, id: i64, settings: &RunSettings) -> Result<Project, Failure> {
    let project = state
        .project(id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    settings.check(&project.settings)?;
    Ok(project)
}

fn waits_for_a_poll(state: &AppState, of: (i64, i64)) -> bool {
    let polls = state.polls.lock().unwrap();
    poll::check_guess(&polls, &state.holds(&polls), of).is_err()
}

/// `tracker_url` is the project's at the time of the Plant.
async fn start_from_line(
    state: Arc<AppState>,
    run: i64,
    of: (i64, i64),
    tracker_url: String,
    start: Start,
    mut farmhand: oneshot::Receiver<Farmhand>,
) {
    let (farmhand, planting, taken_back) = loop {
        // Nobody gives one to a run that the dev took out of the line.
        let Ok(given) = farmhand.await else {
            return;
        };
        let turn = state.turn.lock().await;
        let planting = state.plant_waiting(of, run, start.stage, &given);
        drop(turn);
        let Some(planting) = planting else {
            return;
        };
        // Before the look, which would take a cut-off worktree for one that holds the work item.
        let taken_back = match take_back_cut_off(&state, run, true).await {
            // A triage start would delete it.
            Ok(Some(folder)) => Err(may_hold_work(&folder)),
            other => other.map(drop),
        };
        let mut changes = state.changes.subscribe();
        if taken_back.is_err() || !waits_for_a_poll(&state, of) {
            break (given, planting, taken_back);
        }
        state.planting.lock().unwrap().remove(&of);
        // The next in the line gets it, since the wait has no end in sight.
        drop(given);
        poll::refresh(&state, of.0);
        while waits_for_a_poll(&state, of) {
            let _ = changes.recv().await;
        }
        farmhand = restart::ask_for_farmhand(&state, run, of, false);
    };
    let taken_back = taken_back.map_err(|e| refuse(StatusCode::BAD_GATEWAY, e));
    let project = taken_back.and_then(|()| {
        let project = project_to_plant(&state, of.0, &start.settings)?;
        // Again, for a Plant from before the factory refused a second one in another project.
        let holds = state.holds(&state.polls.lock().unwrap());
        holds.check(of.0, of.1)?;
        if project.tracker_url == tracker_url {
            return Ok(project);
        }
        let message = "The project has another Tracker URL now";
        Err(refuse(StatusCode::CONFLICT, message))
    });
    match project {
        // A failure left its Notice.
        Ok(project) => {
            let _ = start_planted(state, project, of.1, start, planting, farmhand, true).await;
        }
        Err(e) => {
            state.end_unstarted(of, run, &e);
            state.planting.lock().unwrap().remove(&of);
            drop(farmhand);
            poll::refresh(&state, of.0);
        }
    }
}

/// Starts the run of a work item that is in `planting`, and takes it out of there. After a wait in the
/// line nobody hears the error, so a Notice has to tell it.
async fn start_planted(
    state: Arc<AppState>,
    project: Project,
    number: i64,
    start: Start,
    planting: Planting,
    farmhand: Farmhand,
    waited: bool,
) -> Result<i64, Failure> {
    let of = (project.id, number);
    // Before the refresh, which gives any work item a plot.
    let mut kept = poll::kept(&state, project.id);
    if planting.planted && !state.worktrees(project.id).contains(&number) {
        // Only its waiting run keeps it there, and that one must not start out of the scope.
        kept.retain(|kept| *kept != number);
    }
    poll::refresh(&state, project.id);
    let result = prepare_run(&state, project, number, &kept, start, planting).await;
    match &result {
        Err(e) if waited => state.end_unstarted(of, planting.run, e),
        Err(_) => state.drop_unstarted(planting.run),
        Ok(_) => {}
    }
    state.planting.lock().unwrap().remove(&of);
    // The stored agent has the number now. Without one, the farmhand is free.
    drop(farmhand);
    poll::refresh(&state, of.0);
    let run = result?;
    let id = run.id;
    let turns = first_turns(&state, &run);
    launch(&state, run, turns);
    Ok(id)
}

/// Cuts the worktree or takes up the kept one, makes the tracker writes and stores the run. A
/// failure undoes all of it but the commits that a rework run took over from the remote.
async fn prepare_run(
    state: &AppState,
    mut project: Project,
    number: i64,
    on_board: &[i64],
    mut start: Start,
    planting: Planting,
) -> Result<Run, Failure> {
    let tracker = Tracker::of(&project)
        .ok_or_else(|| refuse(StatusCode::INTERNAL_SERVER_ERROR, "unreadable tracker URL"))?;
    let stage = start.stage;
    let failed = |e: String| refuse(StatusCode::BAD_GATEWAY, e);
    let (triages, reworks) = (stage == Stage::Triage, stage == Stage::Rework);
    // Before the cut, since a new worktree holds nothing yet.
    let had_worktree = {
        let polls = state.polls.lock().unwrap();
        state.holds(&polls).has_worktree(project.id, number)
    };
    let project_id = project.id;
    let own = |item: &WorkItem| state.own_unless_held(project_id, had_worktree, item);
    let read_startable = async || {
        let item = if reworks {
            poll::read_one(state, project.id, &tracker, number, on_board).await
        } else {
            tracker.read_one(number, on_board).await
        };
        let mut both = None;
        if let Some(as_read) = item.map_err(failed)? {
            both = Some((own(&as_read)?, as_read));
        }
        let why = match both {
            // Only the open pull request of a factory run has its threads read.
            Some((item, as_read))
                if item.can_start(stage) && (!reworks || item.threads.is_some()) =>
            {
                return Ok((item, as_read));
            }
            Some((item, _)) if item.is_done() => ": it is done".into(),
            Some((item, _)) => match item.taken_by() {
                Some(other) => format!(": it is assigned to {other}"),
                None if reworks => ": it has no open pull request of a factory run".into(),
                None => " in its present state".into(),
            },
            None => ": it is no longer on the board".into(),
        };
        let done = match stage {
            Stage::Triage => "triaged",
            Stage::Rework => "reworked",
            _ => "worked on",
        };
        let message = format!("#{number} cannot be {done}{why}");
        Err(refuse(StatusCode::CONFLICT, message))
    };
    let (item, _) = read_startable().await?;
    let clone_path = &project.clone_path;
    let worktree = worktree_of(state, clone_path, project.id, &tracker, number, stage);
    let earlier = if triages {
        None
    } else {
        state.last_working_run(project.id, number)
    };
    // Of a teardown that a restart cut off. Before the look at the folder, which that git changes.
    if !triages && worktree.exists() {
        let path = worktree.display();
        let message = match end_leftover_git(state, &worktree).await {
            Err(Leftover::NotOurs) => Some(not_ours(&worktree)),
            // Without an earlier run, the refusal below says what to do about the folder.
            Err(Leftover::Unknown) if earlier.is_some() => Some(format!(
                "a git of an earlier start or teardown may still delete the worktree {path}. End that git before you start a run"
            )),
            _ => None,
        };
        if let Some(message) = message {
            return Err(refuse(StatusCode::CONFLICT, message));
        }
    }
    let kept = !triages && worktree.exists();
    if kept && (earlier.is_none() || !is_worktree(&worktree).await) {
        return Err(refuse(StatusCode::CONFLICT, may_hold_work(&worktree)));
    }
    let in_kept = earlier.as_ref().filter(|_| kept);
    // One whose setup never got done is set up as the project has it now: the old way may be broken.
    let set_up =
        in_kept.is_some_and(|run| run.stage != Stage::Setup && !state.is_partly_torn_down(run.id));
    if let Some(Run { project: of, .. }) = in_kept {
        project.repo_url.clone_from(&of.repo_url);
        if set_up {
            let setup = &of.settings.worktree_setup;
            project.settings.worktree_setup.clone_from(setup);
        }
    }
    let work = if triages {
        None
    } else {
        let branch = match earlier.as_ref().and_then(|run| run.branch.clone()) {
            Some(branch) => branch,
            None => branch_name(&project, &item).await.map_err(failed)?,
        };
        let port = match in_kept.and_then(|run| run.port) {
            Some(port) => port,
            None => state.free_port().map_err(failed)?,
        };
        Some((branch, port))
    };
    let branch = work.as_ref().map(|(branch, _)| branch.as_str());
    let sets_up = !triages && !set_up && project.settings.worktree_setup.is_some();
    if sets_up {
        start.stage = Stage::Setup;
    }
    let mut begun = Begun::default();
    let started = async {
        let remember = |begun: &Begun| {
            state
                .remember_start(planting.run, Some(begun))
                .map_err(not_stored)
        };
        if !kept {
            let clone_path = &project.clone_path;
            let branch_exists = match branch {
                Some(branch) => {
                    let list = ["-C", clone_path, "branch", "--list", branch];
                    !run_command("git", &list).await.map_err(failed)?.is_empty()
                }
                None => false,
            };
            // Of an earlier triage.
            if worktree.exists() {
                if let Err(left) = end_leftover_git(state, &worktree).await {
                    let path = worktree.display();
                    return Err(failed(match left {
                        Leftover::NotOurs => not_ours(&worktree),
                        Leftover::Unknown => format!(
                            "could not remove the old worktree {path}: a git of an earlier start may still write into it. End that git and remove the folder before you start a run"
                        ),
                    }));
                }
                tokio::fs::remove_dir_all(&worktree)
                    .await
                    .map_err(|e| failed(format!("could not remove the old worktree: {e}")))?;
            }
            begun.cut = Some(Cut {
                clone_path: clone_path.clone(),
                branch: branch.filter(|_| !branch_exists).map(String::from),
                folder: None,
            });
            remember(&begun)?;
            cut_worktree(
                state,
                clone_path,
                &worktree,
                branch,
                branch_exists,
                earlier.is_some(),
                || state.make_folder(planting.run, &mut begun, &worktree),
            )
            .await
            .map_err(failed)?;
        }
        if let (Some(rework), Some(branch)) = (&mut start.rework, branch) {
            let opened = state.opened_pull_request(project.id, number);
            rework.pull_request = opened.unwrap_or_default().0;
            (rework.base, rework.unpushed) = rework::catch_up(&worktree, branch).await?;
        }
        // Again, since the fetch before the cut can take long enough for someone to take the item.
        let (item, as_read) = read_startable().await?;
        begun.written = tracker.plan_writes(&item, stage).map_err(failed)?;
        remember(&begun)?;
        begun.written = StartWrites::default();
        tracker
            .start_writes(&item, stage, &mut begun.written, |item| own(item).ok())
            .await
            .map_err(failed)?;
        let id = state
            .add_run(
                &project,
                &item,
                &start,
                work.as_ref(),
                begun.written.claimed,
                planting,
            )
            .map_err(|e| failed(format!("could not store the run: {e}")))?;
        let unreadable = || failed("could not read the stored run".into());
        let run = state.run(id).ok_or_else(unreadable)?;
        if !triages && let Err(e) = state.leave_merges_behind(&run, &item, &as_read).await {
            eprintln!("could not store the merges before run {id}: {e}");
        }
        Ok(run)
    }
    .await;
    match started {
        Ok(run) => Ok(run),
        Err((status, Json(mut e))) => {
            let undone = take_back(state, planting.run, &tracker, number, &worktree, begun).await;
            if let Err(undo) = undone {
                let why = e["error"].as_str().unwrap_or_default();
                e = json!({"error": format!("{why}\n\n{undo}")});
            }
            Err((status, Json(e)))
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

/// Of a stage that nobody worked on yet.
fn first_turns(state: &AppState, run: &Run) -> Vec<Turn> {
    let turn = |place| Turn {
        place,
        prompt: stage_prompt(state, run, place),
        resume: false,
    };
    (0..run.agents.len()).map(turn).collect()
}

fn stage_prompt(state: &AppState, run: &Run, place: usize) -> String {
    let subject = Subject {
        tracker: &run.tracker,
        number: run.number,
    };
    let instructions = stages::instructions(
        &run.settings.instruction_files,
        &run.worktree,
        &run.project.clone_path,
    );
    let Some(branch) = &run.branch else {
        return stages::triage_prompt(&subject) + &instructions;
    };
    if run.stage == Stage::Teardown {
        let skill = run.skill().unwrap_or_default();
        let (worktree, clone) = (run.worktree.to_string_lossy(), &run.project.clone_path);
        let prompt = stages::teardown_prompt(&subject, skill, branch, &worktree, clone, run.port);
        return prompt + &instructions;
    }
    let prompt = Work {
        stage: run.stage,
        subject,
        repo_url: &run.project.repo_url,
        branch,
        gates: &run.project.settings.quality_gate_commands,
        port: run.port,
        skill: run.skill(),
        continues: state.continues_a_run(run),
        previous: state.previous_outcome(run).as_ref(),
        review: &state.review_of(run),
        reviewer: place + 1,
        criteria: state.criteria_of(run),
        rework: run.rework.as_ref().map(|rework| Reworking {
            rework,
            results: state.row_results(run.id),
        }),
    }
    .prompt();
    prompt + &instructions
}

/// Starts the turns in the background, and the stages after them.
fn launch(state: &Arc<AppState>, run: Run, turns: Vec<Turn>) {
    let (sender, commands) = mpsc::unbounded_channel();
    state.halts.lock().unwrap().insert(run.id, sender);
    tokio::spawn(run_stages(state.clone(), run, turns, commands));
}

/// Runs all turns at once. Each one without a farmhand waits in the line first. A halt reaches every
/// turn and lands in `halts`.
async fn run_stage(
    state: &Arc<AppState>,
    run: &Arc<Run>,
    turns: Vec<Turn>,
    commands: &mut mpsc::UnboundedReceiver<Halt>,
    halts: &mut Vec<Halt>,
) -> Outcome {
    // The run got here with a place left out only if that one is done.
    let done_before = turns.len() < run.agents.len();
    let (halt, halted) = watch::channel(false);
    let mut at_work = JoinSet::new();
    for turn in turns {
        let Agent {
            id: agent,
            farmhand: mut held,
            ..
        } = run.agents[turn.place];
        // A chore has the one it needs already.
        let waits = held.is_none() && !run.stage.is_chore();
        // Asked for here, and not in the task, so the reviewers stay in order.
        let asked = waits.then(|| state.ask_for_farmhand(run.request(true)));
        let (state, run, mut halted) = (state.clone(), run.clone(), halted.clone());
        at_work.spawn(async move {
            let mut on_halt = pin!(async {
                if halted.wait_for(|halted| *halted).await.is_err() {
                    std::future::pending().await
                }
            });
            if let Some(asked) = asked {
                let farmhand = tokio::select! {
                    biased;
                    () = &mut on_halt => return (None, paused_before_it_began(&state, &run, &turn)),
                    farmhand = asked => farmhand,
                };
                let given = farmhand
                    .map_err(|e| e.to_string())
                    .and_then(|f| state.give_farmhand(agent, &f).map_err(|e| e.to_string()));
                match given {
                    Ok(number) => held = Some(number),
                    Err(e) => return (None, failed(format!("the agent got no farmhand: {e}"))),
                }
                poll::refresh(&state, run.project.id);
            }
            (held, run_agent(&state, &run, &turn, on_halt).await)
        });
    }
    let mut outcomes = vec![];
    loop {
        let ended = tokio::select! {
            ended = at_work.join_next() => ended,
            Some(command) = commands.recv() => {
                halts.push(command);
                halt.send_replace(true);
                continue;
            }
        };
        let Some(ended) = ended else { break };
        let (held, outcome) =
            ended.unwrap_or_else(|e| (None, failed(format!("the agent's task ended: {e}"))));
        outcomes.push(outcome);
        // Otherwise the farmhand stays with the run until the stage ends.
        let others_wait = state.numbers_in_line(run.project.id).contains(&run.number);
        if halts.is_empty() && others_wait {
            if let Some(farmhand) = held
                && let Err(e) = state.take_farmhand_from(run.id, farmhand)
            {
                eprintln!("could not free farmhand {farmhand} of run {}: {e}", run.id);
            }
            poll::refresh(state, run.project.id);
        }
    }
    stage_outcome(outcomes, done_before)
}

fn paused_before_it_began(state: &AppState, run: &Run, turn: &Turn) -> Outcome {
    match state.set_interrupted(run.agents[turn.place].id, Some(&turn.prompt)) {
        Ok(()) => Outcome::new(Status::Interrupted, "Paused before it began."),
        Err(e) => failed(format!("could not store the pause: {e}")),
    }
}

/// One agent that got done is enough. `done_before` is whether one did ahead of a Resume.
fn stage_outcome(mut outcomes: Vec<Outcome>, done_before: bool) -> Outcome {
    let place_of = |status| outcomes.iter().position(|o: &Outcome| o.status == status);
    let decides = place_of(Status::Interrupted).or(place_of(Status::Done));
    if let Some(place) = decides {
        return outcomes.swap_remove(place);
    }
    if done_before {
        return Outcome::new(Status::Done, "An earlier agent of the stage got done.");
    }
    if outcomes.len() == 1 {
        return outcomes.remove(0);
    }
    let first = outcomes[0].status;
    let status = if outcomes.iter().all(|outcome| outcome.status == first) {
        first
    } else {
        Status::Failed
    };
    let summaries: Vec<_> = outcomes
        .iter()
        .map(|o| format!("- {}", o.summary))
        .collect();
    let summary = format!("Every reviewer failed:\n{}", summaries.join("\n"));
    Outcome::new(status, summary)
}

/// For a run whose stage got done. `None` ends the run. An error is for the dev, and for the agent
/// that tries the stage again.
async fn next_stage(state: &AppState, run: &Run) -> Result<Option<Stage>, String> {
    let next = match (&run.rework, run.stage) {
        (Some(rework), Stage::Rework) => match rework::check_fix(state, run, rework).await {
            Ok(false) if rework.unpushed => Ok(Some(Stage::Push)),
            Ok(false) => Ok(Some(Stage::Summary)),
            checked => checked.map(|_| None),
        },
        (_, Stage::Push) => rework::check_push(state, run).await.map(|()| None),
        _ => Ok(None),
    };
    if let Err(e) = &next
        && let Some(mut outcome) = state.outcome_of(run.id, run.agents[0].id)
    {
        outcome.status = Status::Failed;
        outcome.summary = format!("{e}\n\nWhat the stage did: {}", outcome.summary);
        store_failure(state, run, &outcome);
    }
    if let Some(next) = next? {
        return Ok(Some(next));
    }
    let checks = run.settings.browser_checks();
    let reworks = run.rework.is_some();
    Ok(run.stage.next(&state.review_of(run), checks, reworks))
}

/// The prompt of a retry reads it from there.
fn store_failure(state: &AppState, run: &Run, outcome: &Outcome) {
    let file = AgentFiles::of(state, run.id, run.agents[0].id).outcome;
    if let Err(e) = std::fs::write(file, json!(outcome).to_string()) {
        eprintln!("could not write the outcome of run {}: {e}", run.id);
    }
}

/// Runs the turns and then the stages after them, until one does not end done or the dev halts the
/// run.
async fn run_stages(
    state: Arc<AppState>,
    run: Run,
    mut turns: Vec<Turn>,
    mut commands: mpsc::UnboundedReceiver<Halt>,
) {
    let mut run = Arc::new(run);
    let mut halts = vec![];
    let outcome = loop {
        let outcome = run_stage(&state, &run, turns, &mut commands, &mut halts).await;
        while let Ok(halt) = commands.try_recv() {
            halts.push(halt);
        }
        if outcome.status != Status::Done || stop_in(&halts).is_some() {
            break outcome;
        }
        let next = match next_stage(&state, &run).await {
            Ok(Some(next)) => next,
            Ok(None) => break outcome,
            Err(e) => break failed(e),
        };
        if matches!(run.stage, Stage::DraftPr | Stage::Push) {
            reread(&state, &run).await;
        }
        run = match state.enter_stage(&run, next) {
            Ok(run) => Arc::new(run),
            Err(e) => break failed(e),
        };
        turns = first_turns(&state, &run);
        if !halts.is_empty() {
            // The Pause came as the stage before ended, so Resume starts this one.
            let pause = |turn| paused_before_it_began(&state, &run, turn);
            break stage_outcome(turns.iter().map(pause).collect(), false);
        }
        poll::refresh(&state, run.project.id);
    };
    state.halts.lock().unwrap().remove(&run.id);
    // These came while the agent was ending, such as a Stop after a Pause.
    while let Ok(halt) = commands.try_recv() {
        halts.push(halt);
    }
    let ended_badly = matches!(
        outcome.status,
        Status::Failed | Status::Blocked | Status::MissingSkill
    );
    let notice = ended_badly.then_some((outcome.status.name(), outcome.summary.as_str()));
    let result = if let Some(stop) = stop_in(&halts) {
        stop_run(&state, &run, stop, notice).await
    } else if outcome.status == Status::Done {
        // A stage that got done before the dev's Pause reached it goes on.
        finish(&state, &run, &outcome).await
    } else {
        let stored = state.pause_run(&run, notice);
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

/// An outside edit wins over the dev's own Stop: only that one leaves the tracker alone.
fn stop_in(halts: &[Halt]) -> Option<&Stop> {
    let stops = halts.iter().filter_map(|h| h.stop.as_ref());
    stops.max_by_key(|stop| matches!(stop, Stop::Outside(_)))
}

/// Ends a run whose last stage got done.
async fn finish(state: &Arc<AppState>, run: &Run, outcome: &Outcome) -> Result<(), String> {
    let stored = match wind_up(state, run, None).await {
        Ok(()) => {
            let notice = (RUN_FINISHED, &*outcome.summary);
            state.end_run(run, "finished", run.branch.is_some().then_some(notice))
        }
        Err(e) => {
            let summary = &outcome.summary;
            let e = format!(
                "The stage got done, but the run could not end: {e}\n\nWhat the stage did: {summary}"
            );
            store_failure(state, run, &failed(e.clone()));
            state.pause_run(run, Some((Status::Failed.name(), &e)))
        }
    };
    stored.map_err(|e| format!("could not store the end of run {}: {e}", run.id))
}

/// An error leaves the run paused, so it still remembers a claim that was not released. `notice` is
/// for that case.
async fn stop_run(
    state: &Arc<AppState>,
    run: &Run,
    stop: &Stop,
    notice: Option<(&str, &str)>,
) -> Result<(), String> {
    let ended = wind_up(state, run, Some(stop)).await;
    let stored = match (&ended, stop) {
        (Ok(()), Stop::ByDev) => state.end_run(run, "stopped", None),
        (Ok(()), Stop::Outside(edit)) => state.end_outside(run, edit),
        (Err(_), _) => state.pause_run(run, notice),
    };
    stored.map_err(|e| format!("could not store the end of run {}: {e}", run.id))?;
    ended
}

/// Releases the claim of a run that the dev stopped, and of a triage that left no ready tag. Only
/// the worktree of a triage run goes: any other holds the run's work.
async fn wind_up(state: &AppState, run: &Run, stop: Option<&Stop>) -> Result<(), String> {
    let triaged = run.stage == Stage::Triage;
    let release = run.claimed
        && match stop {
            None => triaged && !has_ready_tag(run).await?,
            Some(Stop::ByDev) => true,
            Some(Stop::Outside(_)) => false,
        };
    if release {
        run.tracker.release(run.number).await?;
    }
    if triaged {
        remove_worktree(state, &run.project.clone_path, &run.worktree).await;
    }
    reread(state, run).await;
    Ok(())
}

/// Brings in what the run changed on the tracker, ahead of the next poll.
async fn reread(state: &AppState, run: &Run) {
    poll::reread(state, run.project.id, &run.tracker, run.number).await;
}

async fn has_ready_tag(run: &Run) -> Result<bool, String> {
    let item = run.tracker.read_one(run.number, &[run.number]).await?;
    Ok(item.is_some_and(|i| !i.ready_tags().is_empty()))
}

/// Ends the live agents of a run and waits until the run is stored. `None` when no agent is live.
async fn halt(state: &AppState, run: i64, stop: Option<Stop>) -> Option<Result<(), String>> {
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
    if let Some(run) = state.run(id)
        && state.pause_waiting(&run).map_err(not_stored)?
    {
        poll::refresh(&state, run.project.id);
        return Ok(Json(json!({})));
    }
    ended(halt(&state, id, None).await.ok_or_else(not_now)?)
}

pub async fn stop(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    end_early(state, id, Stop::ByDev).await
}

async fn end_early(state: Arc<AppState>, id: i64, stop: Stop) -> Result<Json<Value>, Failure> {
    if let Some(result) = halt(&state, id, Some(stop.clone())).await {
        return ended(result);
    }
    // A task of its own: a closed browser tab must not cut the undo of its start in half.
    let un_planting = tokio::spawn({
        let state = state.clone();
        async move { state.un_plant(id).await }
    });
    let un_planted = un_planting.await;
    if let Some(project) = un_planted
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))?
    {
        poll::refresh(&state, project);
        return Ok(Json(json!({})));
    }
    let run = run_or_404(&state, id)?;
    state.pause_waiting(&run).map_err(not_stored)?;
    if !take_paused(&state.db.lock().unwrap(), id).map_err(not_stored)? {
        return Err(not_now());
    }
    // A task of its own: a closed browser tab must not cut the claim release in half.
    let stopping = tokio::spawn(async move {
        // A run that ended badly has its Notice already.
        let result = stop_run(&state, &run, &stop, None).await;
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
    let run = run_or_404(&state, id)?;
    let mut farmhand = state.queue_retry(&run, note.trim())?;
    if let Ok(farmhand) = farmhand.try_recv() {
        go_on(&state, id, farmhand)?;
    } else {
        poll::refresh(&state, run.project.id);
        tokio::spawn(go_on_from_line(state, id, farmhand));
    }
    Ok(Json(json!({})))
}

async fn go_on_from_line(state: Arc<AppState>, id: i64, farmhand: oneshot::Receiver<Farmhand>) {
    // Nobody gives one to a run that the dev took out of the line.
    if let Ok(farmhand) = farmhand.await
        && let Err((_, Json(e))) = go_on(&state, id, farmhand)
    {
        eprintln!("could not go on with run {id}: {e}");
    }
}

/// The end of a run's wait for its Resume or Retry stage. A failure puts it back to paused.
fn go_on(state: &Arc<AppState>, id: i64, farmhand: Farmhand) -> Result<(), Failure> {
    let before = run_or_404(state, id)?;
    let started = state.start_retry(&before, &farmhand).or_else(|e| {
        state.pause_waiting(&before)?;
        Err(e)
    });
    drop(farmhand);
    let Some((again, note)) = started.map_err(not_stored)? else {
        return Ok(());
    };
    let run = run_or_404(state, id)?;
    let turn = |again: Again| {
        let mut prompt = if let Some(unread) = again.unread {
            unread
        } else if again.resume {
            CONTINUE.into()
        } else {
            let ended = state.outcome_of(id, before.agents[again.place].id);
            stage_prompt(state, &run, again.place) + &stages::retry(ended)
        };
        if !note.is_empty() {
            prompt += &format!("\n\nThe dev's note:\n{note}\n");
        }
        Turn {
            place: again.place,
            prompt,
            resume: again.resume,
        }
    };
    let turns = again.into_iter().map(turn).collect();
    let project = run.project.id;
    launch(state, run, turns);
    poll::refresh(state, project);
    Ok(())
}

pub async fn set_up_again(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let mut run = run_or_404(&state, id)?;
    if !is_worktree(&run.worktree).await {
        let message = "The worktree is gone. The next run of the work item cuts it again";
        return Err(refuse(StatusCode::CONFLICT, message));
    }
    let own = state.start_setup(&mut run)?;
    poll::refresh(&state, run.project.id);
    tokio::spawn(run_setup_again(state, run, own));
    Ok(Json(json!({})))
}

/// Returns the dev's halts too, which wait for their answer.
async fn run_chore(
    state: &Arc<AppState>,
    chore: &Arc<Run>,
    OwnChore {
        mut commands,
        farmhand: _farmhand,
    }: OwnChore,
) -> (Outcome, Vec<Halt>) {
    let mut halts = vec![];
    let turns = first_turns(state, chore);
    let outcome = run_stage(state, chore, turns, &mut commands, &mut halts).await;
    state.halts.lock().unwrap().remove(&chore.id);
    while let Ok(halt) = commands.try_recv() {
        halts.push(halt);
    }
    (outcome, halts)
}

async fn run_setup_again(state: Arc<AppState>, setup: Run, own: OwnChore) {
    let setup = Arc::new(setup);
    let (outcome, halts) = run_chore(&state, &setup, own).await;
    if !matches!(outcome.status, Status::Done | Status::Interrupted) {
        let db = state.db.lock().unwrap();
        let body = &outcome.summary;
        let asker = setup.asker(setup.agents[0].id);
        if let Err(e) = inbox::insert_notice(&db, &asker, SETUP_FAILED, body) {
            eprintln!("could not store the failed setup of run {}: {e}", setup.id);
        }
    }
    // A Stop is for the run too, as long as that one is not over.
    let result = if let Some(stop) = stop_in(&halts)
        && take_paused(&state.db.lock().unwrap(), setup.id).unwrap_or(false)
        && let Some(run) = state.run(setup.id)
    {
        stop_run(&state, &run, stop, None).await
    } else {
        Ok(())
    };
    state.end_chore(&setup);
    for halt in halts {
        let _ = halt.done.send(result.clone());
    }
}

fn failed(summary: String) -> Outcome {
    Outcome::new(Status::Failed, summary)
}

/// Reads the outcome file that the agent of a writing stage has to leave.
fn reported(stage: Stage, file: &Path, tracker_writes: bool) -> Result<Outcome, String> {
    let written = std::fs::read(file).map_err(|_| "the agent wrote no outcome file")?;
    let mut clip = None;
    let outcome = serde_json::from_slice(&written).and_then(|mut written: Value| {
        // Only the read-only stages have findings, and only a browser check has criteria. The agent
        // may use the names for something else.
        if let Some(fields) = written.as_object_mut() {
            fields.remove("findings");
            fields.remove("clipFailed");
            if stage != Stage::Rework {
                fields.remove("rows");
            }
            clip = fields.remove("clip");
            // A check that could not check anything has a reason to show, which a bad entry must not hide.
            let readable = |c: &Value| Vec::<CriterionResult>::deserialize(c).is_ok();
            let is_done = fields.get("status") == Some(&json!(Status::Done));
            let needed = is_done || fields.get("criteria").is_some_and(readable);
            if !stage.is_browser_check() || !needed {
                fields.remove("criteria");
            }
        }
        serde_json::from_value::<Outcome>(written)
    });
    let mut outcome = outcome.map_err(|e| format!("the agent's outcome file is not valid: {e}"))?;
    if stage == Stage::FinalBrowserCheck {
        match clip::named_by_agent(file, clip) {
            Ok(clip) => outcome.clip = Some(clip),
            Err(why) => outcome.clip_failed = Some(why),
        }
    }
    let failing = outcome.failing_criteria();
    if !failing.is_empty() && outcome.status != Status::Interrupted {
        // Whatever the agent made of it: no later stage may go on from here.
        outcome.status = Status::Blocked;
        let summary = &outcome.summary;
        outcome.summary = format!("These acceptance criteria still fail:\n\n{failing}\n{summary}");
    }
    let link = outcome.pull_request.as_deref().unwrap_or_default();
    let has_link = link.starts_with("https://") || !tracker_writes;
    match outcome.status {
        Status::Interrupted => Err("the agent's outcome file has no valid status".into()),
        Status::Done if stage == Stage::DraftPr && !has_link => Err(format!(
            "the outcome file has no link to the pull request. The agent's summary: {}",
            outcome.summary
        )),
        Status::Done if stage.is_browser_check() && outcome.criteria.is_empty() => Err(format!(
            "the outcome file has no result of any acceptance criterion. The agent's summary: {}",
            outcome.summary
        )),
        _ => Ok(outcome),
    }
}

/// The port of a browser check whose app does not answer.
async fn silent_port(state: &AppState, run: &Run) -> Option<i64> {
    let starts_app = run.project.settings.worktree_setup.is_some();
    let port = run
        .port
        .filter(|_| run.stage.is_browser_check() && starts_app)?;
    (!port_gets(state, port, true).await).then_some(port)
}

/// Whether the port comes to answer, or to be silent. An app may take a moment to start or to end,
/// so it gets as long as a paused agent.
async fn port_gets(state: &AppState, port: i64, answering: bool) -> bool {
    let there = async {
        let answers = async || TcpStream::connect(("localhost", port as u16)).await.is_ok();
        while answers().await != answering {
            sleep(Duration::from_millis(200)).await;
        }
    };
    timeout(state.grace, there).await.is_ok()
}

async fn run_agent(
    state: &AppState,
    run: &Run,
    turn: &Turn,
    halt: impl Future<Output = ()>,
) -> Outcome {
    let (prompt, resume) = (turn.prompt.as_str(), turn.resume);
    let Agent {
        id: agent,
        ref session_id,
        ..
    } = run.agents[turn.place];
    let line = AtomicU64::new(0);
    let (began, halted) = (AtomicBool::new(false), AtomicBool::new(false));
    let mut halt = pin!(async {
        halt.await;
        halted.store(true, Ordering::Relaxed);
    });
    let close_questions = |ended: bool| {
        if let Err(e) = state.close_questions(agent, ended) {
            eprintln!("could not close the questions of agent {agent}: {e}");
        }
    };
    let drop_read_feedback = || {
        if run.stage.takes_feedback()
            && let Err(e) = state.drop_read_feedback(run.id)
        {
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
        // The next agent needs what this one would have read, such as the dev's note.
        let keep_prompt = || {
            let keep = "UPDATE agents SET unread_prompt = ?1 WHERE id = ?2";
            let kept = state.db.lock().unwrap().execute(keep, params![prompt, agent]);
            kept.map_err(|e| format!("could not store the prompt: {e}"))
        };
        // Before the spawn, whose error for it reads as if the program were missing.
        // In a plain folder there, git would act on the clone.
        let directories = if is_worktree(&run.worktree).await {
            run.directories()
        } else {
            Err(format!(
                "The worktree folder of this run is gone: {}. Put it back and retry the stage, or stop the run and start a new one.",
                run.worktree.display()
            ))
        };
        if directories.is_err() {
            keep_prompt()?;
        }
        let (start_directory, added_directories) = directories?;
        let silent = tokio::select! {
            silent = silent_port(state, run) => silent,
            () = &mut halt => return Ok(Outcome::interrupted()),
        };
        if let Some(port) = silent {
            keep_prompt()?;
            let summary = format!(
                "Nothing answers on port {port}, where the worktree setup starts the app, so no agent started. Run setup again in the run's bar, then retry the stage."
            );
            return Ok(Outcome::new(Status::Blocked, summary));
        }
        let writes = tracker_writes::are_on();
        let (queued, feedback) = if run.stage.takes_feedback() {
            state
                .listen_for_feedback(run.id)
                .map_err(|e| format!("could not read the stored feedback: {e}"))?
        } else {
            (Vec::new(), mpsc::unbounded_channel().1)
        };
        let mut prompt = stages::with_feedback(prompt, &queued);
        if !run.stage.is_read_only() {
            prompt += &stages::outcome_request(run.stage, &files.report);
        }
        if run.stage == Stage::Review {
            prompt = stages::without_review_options(&prompt);
        }
        match (writes, resume) {
            (false, _) => prompt += &format!("\n{}", stages::writes_off(run.stage, &run.tracker)),
            // The session may have begun while they were off.
            (true, true) => prompt += "\nTracker writes are switched on.",
            (true, false) => {}
        }
        let stage = run.stage.name();
        let script = run.entry(run.stage, EntryKind::Script);
        let mut child = match script {
            Some(script) => setup::spawn(script, &run.worktree, run.port, &files.output)
                .map_err(|e| format!("could not start the {stage} script: {e}"))?,
            None => agent::spawn(&Spawn {
                stage: run.stage,
                group: run.settings.group_of(run.stage),
                start_directory: &start_directory,
                added_directories: &added_directories,
                run_folder: &files.folder,
                session_id,
                resume,
                tracker_writes: writes,
                environment: &run.project.settings.environment_variables,
                port: run.port,
            })
            .map_err(|e| format!("could not start claude: {e}"))?,
        };
        let mut started = String::new();
        if let Some(pid) = child.id() {
            started = start_time(pid).await;
            state
                .set_agent_process(agent, pid, &started)
                .map_err(|e| format!("could not store the agent's process: {e}"))?;
        }
        let asker = run.asker(agent);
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
        let result = if script.is_some() {
            let ended = setup::wait(&mut child, stage, &files.output, halt, state.grace).await;
            ended.map(Some)
        } else {
            agent::converse(
                &mut child,
                &prompt,
                run.skill(),
                log,
                handlers,
                feedback,
                halt,
                state.grace,
            )
            .await
        };
        // One that ended by itself has no id any more, so nothing of it is killed.
        if let Some(pid) = child.id() {
            kill_tree(pid, &started).await;
            let _ = child.kill().await;
        }
        match result? {
            Some(judged) if run.stage == Stage::Judge && judged.status == Status::Done => {
                let lost = judged.findings.is_empty() && !state.review_of(run).found.is_empty();
                if lost || !are_judged(&judged.findings) {
                    return Err("the Judge left findings out or unchecked".into());
                }
                Ok(judged)
            }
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
    // A chore is safe to run twice, so after a Pause it starts over.
    if outcome.status == Status::Interrupted && !run.stage.is_chore() {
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
    fn one_reviewer_that_got_done_is_enough() {
        use Status::{Blocked, Done, Failed, Interrupted};
        let of = |statuses: &[Status], done_before| {
            let outcomes = statuses.iter().map(|s| Outcome::new(*s, s.name()));
            stage_outcome(outcomes.collect(), done_before)
        };
        assert_eq!(of(&[Failed, Done, Blocked], false).status, Done);
        assert_eq!(of(&[Done, Interrupted], false).status, Interrupted);
        assert_eq!(of(&[Failed, Failed], true).status, Done);
        assert_eq!(of(&[Blocked, Blocked], false).status, Blocked);
        let mixed = of(&[Failed, Blocked], false);
        assert_eq!(mixed.status, Failed);
        assert_eq!(mixed.summary, "Every reviewer failed:\n- failed\n- blocked");
        assert_eq!(of(&[Blocked], false).summary, "blocked");
    }

    #[test]
    fn a_plant_during_a_save_takes_the_project_as_saved() {
        let db = Connection::open_in_memory().unwrap();
        let state = AppState::new(db, "unused".into(), Duration::ZERO, Duration::ZERO, 24);
        let store = |sql: &str| state.db.lock().unwrap().execute(sql, []).unwrap();
        store(
            "INSERT INTO projects (id, name, tracker, tracker_url, clone_path, repo_url)
             VALUES (1, '', 'github', '', '/old', '')",
        );
        // As a save does until the project is stored.
        let saving = state.planting.lock().unwrap();
        let start = Start {
            stage: Stage::Verify,
            settings: RunSettings::default(),
            rework: None,
        };
        let plant = std::thread::spawn({
            let state = state.clone();
            move || state.plant((1, 41), &start).unwrap().0
        });
        std::thread::sleep(Duration::from_millis(200));
        store("UPDATE projects SET clone_path = '/new'");
        drop(saving);

        assert_eq!(plant.join().unwrap().clone_path, "/new");
    }

    #[test]
    fn a_session_id_is_a_version_4_uuid() {
        assert_eq!(
            uuid_v4("00112233445566778899aabbccddeeff"),
            "00112233-4455-4677-8899-aabbccddeeff"
        );
    }
}
