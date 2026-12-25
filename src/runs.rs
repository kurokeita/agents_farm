use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;

use crate::agent::{self, Handlers, Spawn};
use crate::azure::Scope;
use crate::branch;
use crate::inbox::{self, Asker, RUN_FINISHED, SETUP_FAILED};
use crate::poll::{self, PollResult, StartWrites, Tracker};
use crate::processes::{kill_tree, start_time};
use crate::projects::{
    AppState, EntryKind, FARMHAND_LIMIT, Failure, Project, Settings, WorktreeEntry, refuse,
    run_command,
};
use crate::review::{Finding, Review, are_judged};
use crate::run_settings::RunSettings;
use crate::setup;
use crate::stages::{self, Stage, Subject, Work};
use crate::stream::{Event, Outcome, Status};
use crate::tracker_writes;
use crate::transcript::AgentFiles;
use crate::work_items::{State as LocalState, WorkItem};

pub mod teardown;

/// The prompt of an agent that goes on in the session of the one before.
pub(crate) const CONTINUE: &str = "Continue. If a question of yours got no answer, ask it again. A command that was cut off may have had its effect, so check before you repeat it.";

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
        port INTEGER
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

/// A setup or a teardown beside a run that is paused or over. The stored run keeps its state, so a
/// restart in the middle finds it as it was.
#[derive(Clone, Copy)]
pub struct Chore {
    run: i64,
    stage: Stage,
    /// `None` for a teardown that needs neither a script nor a skill.
    agent: Option<i64>,
    /// `None` for a script.
    farmhand: Option<i64>,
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
    /// `None` for a script, and for a reviewer that waits for one.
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

    fn farmhands(&self) -> impl Iterator<Item = i64> {
        self.agents.iter().filter_map(|agent| agent.farmhand)
    }

    fn skill(&self) -> Option<&str> {
        let entry = self.entry(self.stage, EntryKind::Skill);
        self.stage.skill().or(entry.map(|e| e.name.as_str()))
    }
}

/// The dev's Pause or Stop of a run with a live agent.
pub struct Halt {
    stop: bool,
    /// Gets the result once every agent has ended and the run is stored.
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
    /// By the dev's Pause or Stop, so a paused run goes on with Resume, not with Retry stage.
    interrupted: bool,
    last_event_at: Option<u64>,
    /// Where the app of its worktree runs. `None` without a worktree setup, which starts the app,
    /// and once a later run has the worktree or the folder is gone.
    port: Option<i64>,
    /// Those the run has reached, in order.
    stages: Vec<ReachedStage>,
    reviewers: usize,
    /// What no agent has read yet, the oldest first.
    feedback: Vec<String>,
}

#[derive(Serialize, Clone, PartialEq, Debug)]
struct ReachedStage {
    stage: String,
    /// The latest one at each place.
    agents: Vec<i64>,
}

fn next_farmhands(busy: &[BusyFarmhand], freed: &[i64], count: usize) -> Vec<i64> {
    let last_freed_first = freed.iter().rev().copied();
    let mut next = vec![];
    for number in last_freed_first.chain(0..FARMHAND_LIMIT) {
        let is_free = busy.iter().all(|b| b.farmhand != number) && !next.contains(&number);
        if is_free && next.len() < count {
            next.push(number);
        }
    }
    next
}

impl AppState {
    pub fn busy_farmhands(&self) -> Vec<BusyFarmhand> {
        let planting = self.planting.lock().unwrap();
        self.busy_with(&planting, &self.chores.lock().unwrap())
    }

    fn busy_with(
        &self,
        planting: &BTreeMap<(i64, i64), Planting>,
        chores: &BTreeMap<(i64, i64), Chore>,
    ) -> Vec<BusyFarmhand> {
        // Only the run's first farmhand fetches the seed. The other reviewers walk straight in.
        let mut busy = self.rows(
            "SELECT DISTINCT a.farmhand, r.project_id, r.work_item,
                EXISTS (SELECT 1 FROM inbox i JOIN agents q ON q.id = i.agent_id
                    WHERE q.run_id = r.id AND q.farmhand = a.farmhand),
                COALESCE(r.planted, 1) AND a.farmhand IS
                    (SELECT f.farmhand FROM agents f WHERE f.run_id = r.id ORDER BY f.id LIMIT 1)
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
        let asking = "SELECT agent_id FROM inbox WHERE kind = 'question'";
        let asking: Vec<i64> = self.rows(asking, [], |r| r.get(0));
        let planting = planting
            .iter()
            .map(|(of, p)| (of, p.farmhand, false, p.planted));
        let chores = chores.iter().filter_map(|(of, chore)| {
            Some((of, chore.farmhand?, asking.contains(&chore.agent?), false))
        });
        for (&(project, work_item), farmhand, waiting_on_dev, planted) in planting.chain(chores) {
            if busy.iter().all(|b| b.farmhand != farmhand) {
                busy.push(BusyFarmhand {
                    farmhand,
                    project,
                    work_item,
                    waiting_on_dev,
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
        self.check_not_removing(project_id)?;
        let chores = self.chores.lock().unwrap();
        if let Some(chore) = chores.get(&(project_id, number)) {
            return Err(chore.in_the_way());
        }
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
        let taken = Planting {
            farmhand: self.free_farmhand(&self.busy_with(&planting, &chores))?,
            state: stage.work_item_state(),
            planted,
        };
        planting.insert((project_id, number), taken);
        Ok(taken)
    }

    fn free_farmhand(&self, busy: &[BusyFarmhand]) -> Result<i64, Failure> {
        self.free_farmhands(busy, 1).pop().ok_or_else(all_busy)
    }

    /// As many as there are, up to `count`.
    fn free_farmhands(&self, busy: &[BusyFarmhand], count: usize) -> Vec<i64> {
        let mut freed = self.freed_farmhands.lock().unwrap();
        let farmhands = next_farmhands(busy, &freed, count);
        freed.retain(|f| !farmhands.contains(f));
        farmhands
    }

    /// Turns `run` into its new setup, with what ends that one early.
    fn start_setup(&self, run: &mut Run) -> Result<mpsc::UnboundedReceiver<Halt>, Failure> {
        let refused = |message: &str| refuse(StatusCode::CONFLICT, message);
        if run.port.is_none() || run.project.settings.worktree_setup.is_none() {
            return Err(refused("The worktree of this run has no setup"));
        }
        let last = self.last_working_run(run.project.id, run.number);
        if last.is_none_or(|last| last.id != run.id) {
            return Err(refused("A later run has the worktree now"));
        }
        let of = (run.project.id, run.number);
        let planting = self.planting.lock().unwrap();
        let mut chores = self.chores.lock().unwrap();
        self.check_not_removing(run.project.id)?;
        if let Some(chore) = chores.get(&of) {
            return Err(chore.in_the_way());
        }
        let sql = "SELECT r.state = 'paused', EXISTS (SELECT 1 FROM runs o
                WHERE o.project_id = r.project_id AND o.tracker_url = r.tracker_url
                    AND o.work_item = r.work_item AND o.state NOT IN ('stopped', 'finished')
                    AND (o.id != r.id OR o.state = 'running'))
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
        self.start_chore(&planting, &mut chores, run, Stage::Setup)
    }

    /// Turns `run` into its new setup or teardown, with what ends that one early.
    fn start_chore(
        &self,
        planting: &BTreeMap<(i64, i64), Planting>,
        chores: &mut BTreeMap<(i64, i64), Chore>,
        run: &mut Run,
        stage: Stage,
    ) -> Result<mpsc::UnboundedReceiver<Halt>, Failure> {
        let farmhand = if run.entry(stage, EntryKind::Skill).is_none() {
            None
        } else {
            Some(self.free_farmhand(&self.busy_with(planting, chores))?)
        };
        let (session_id, id) = {
            let db = self.db.lock().unwrap();
            let session_id = new_uuid(&db).map_err(not_stored)?;
            // Without the farmhand: `chores` holds it, and a run that is retried must not count it.
            add_agent(&db, run.id, stage, 0, &session_id, None).map_err(not_stored)?;
            (session_id, db.last_insert_rowid())
        };
        run.stage = stage;
        run.agents = vec![Agent {
            id,
            session_id,
            farmhand,
        }];
        let chore = Chore {
            run: run.id,
            stage,
            agent: Some(id),
            farmhand,
        };
        chores.insert((run.project.id, run.number), chore);
        let (sender, commands) = mpsc::unbounded_channel();
        self.halts.lock().unwrap().insert(run.id, sender);
        Ok(commands)
    }

    fn end_chore(&self, run: &Run) {
        let of = (run.project.id, run.number);
        let chore = self.chores.lock().unwrap().remove(&of);
        let farmhand = chore.and_then(|chore| chore.farmhand);
        self.freed_farmhands.lock().unwrap().extend(farmhand);
        poll::refresh(self, run.project.id);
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
        let chores = self.chores.lock().unwrap().clone();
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
                        THEN r.port END, r.run_settings
                 FROM runs r WHERE r.project_id = ?1 AND r.{OF_ITS_TRACKER} ORDER BY r.id DESC"
            ),
            [project_id],
            |r| {
                let (work_item, id) = (r.get(0)?, r.get(1)?);
                let mut with_agent = chores.values().filter(|chore| chore.agent.is_some());
                let (stage, state) = match with_agent.find(|chore| chore.run == id) {
                    Some(chore) => (chore.stage.name().into(), "running".into()),
                    None => (r.get(2)?, r.get(3)?),
                };
                let port: Option<i64> = r.get(5)?;
                let stages = stages.remove(&id).unwrap_or_default();
                let at_stage = stages.iter().find(|reached| reached.stage == stage);
                let agents = at_stage.iter().flat_map(|reached| &reached.agents);
                let last_events = agents
                    .filter_map(|agent| AgentFiles::of(self, id, *agent).last_event_at().ok());
                let run = ListedRun {
                    id,
                    state,
                    interrupted: r.get(4)?,
                    last_event_at: last_events.max(),
                    port: port.filter(|_| worktrees.contains(&work_item)),
                    reviewers: RunSettings::stored(r.get(6)?).reviewer_count(),
                    stage,
                    stages,
                    feedback: feedback.remove(&id).unwrap_or_default(),
                };
                Ok((work_item, run))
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
    /// the process dies at once. `work` is the branch and the port of a working run.
    fn add_run(
        &self,
        project: &Project,
        work_item: i64,
        Start { stage, settings }: &Start,
        work: Option<&(String, i64)>,
        claimed: bool,
        planting: Planting,
    ) -> rusqlite::Result<i64> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO runs (project_id, work_item, stage, state, claimed, tracker_url, branch,
                settings, planted, clone_path, repo_url, run_settings, port)
             VALUES (?1, ?2, ?3, 'running', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                project.id,
                work_item,
                stage.name(),
                claimed,
                project.tracker_url,
                work.map(|(branch, _)| branch),
                json!(project.settings).to_string(),
                planting.planted,
                project.clone_path,
                project.repo_url,
                json!(settings).to_string(),
                work.map(|(_, port)| port),
            ],
        )?;
        let run = tx.last_insert_rowid();
        let session_id = new_uuid(&tx)?;
        add_agent(&tx, run, *stage, 0, &session_id, Some(planting.farmhand))?;
        tx.commit()?;
        Ok(run)
    }

    /// Hands the run on to the fresh agents of `stage`. One goes on with the farmhand of the run, and
    /// the others get those that are free, if any.
    fn enter_stage(&self, run: &Run, stage: Stage) -> Result<Run, String> {
        let agents = match stage {
            Stage::Review => run.settings.reviewer_count(),
            _ => 1,
        };
        let kept = run.farmhands().next();
        // Held to the end, so nobody else takes the same farmhands.
        let planting = self.planting.lock().unwrap();
        let busy = self.busy_with(&planting, &self.chores.lock().unwrap());
        let mut farmhands = vec![kept];
        farmhands.extend(self.free_farmhands(&busy, agents - 1).into_iter().map(Some));
        farmhands.resize(agents, None);
        let stored = || {
            let mut db = self.db.lock().unwrap();
            let tx = db.transaction()?;
            tx.execute(
                "UPDATE runs SET stage = ?1 WHERE id = ?2",
                params![stage.name(), run.id],
            )?;
            tx.execute(
                "UPDATE agents SET farmhand = NULL WHERE run_id = ?1 AND farmhand != ?2",
                params![run.id, kept],
            )?;
            for (place, farmhand) in farmhands.into_iter().enumerate() {
                let session_id = new_uuid(&tx)?;
                add_agent(&tx, run.id, stage, place, &session_id, farmhand)?;
            }
            tx.commit()
        };
        stored().map_err(|e: rusqlite::Error| format!("could not store the next stage: {e}"))?;
        let done_with = run.farmhands().filter(|farmhand| Some(*farmhand) != kept);
        self.freed_farmhands.lock().unwrap().extend(done_with);
        self.run(run.id)
            .ok_or_else(|| "could not read the stored run".into())
    }

    /// Gives an agent the farmhand that the reviewer before it is done with.
    fn hand_over(&self, farmhand: Option<i64>, agent: i64) -> rusqlite::Result<()> {
        let sql = "UPDATE agents SET farmhand = ?1 WHERE id = ?2";
        self.db
            .lock()
            .unwrap()
            .execute(sql, params![farmhand, agent])?;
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
        // A Retry stage leaves several Fix agents, each with its own results. The latest wins.
        let fixers = "SELECT id FROM agents WHERE run_id = ?1 AND stage = 'fix' ORDER BY id DESC";
        let fixers = self.rows(fixers, [run.id], |r| r.get(0)).into_iter();
        let fixes = fixers.filter_map(|agent| self.outcome_of(run.id, agent));
        Review {
            reviewers: run.settings.reviewer_count(),
            failed: reviews.len() - done,
            found: findings(reviews),
            judged: findings(outcomes(Stage::Judge)),
            fixes: fixes.flat_map(|outcome| outcome.fixes).collect(),
        }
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
        );
        type Clone = (Option<String>, Option<String>);
        let row: rusqlite::Result<(Row, OfTheRun, Clone)> = self.db.lock().unwrap().query_row(
            "SELECT project_id, tracker_url, work_item, claimed, stage, branch, settings,
                run_settings, port, clone_path, repo_url
             FROM runs WHERE id = ?1",
            [id],
            |r| {
                let row = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
                let stage = stage_in(r, 4)?;
                let of_the_run = (stage, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?);
                Ok((row, of_the_run, (r.get(9)?, r.get(10)?)))
            },
        );
        let (row, of_the_run, (clone_path, repo_url)) = row.ok()?;
        let (stage, branch, settings, run_settings, port) = of_the_run;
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
        // A run from before these columns has neither.
        project.clone_path = clone_path.unwrap_or(project.clone_path);
        project.repo_url = repo_url.unwrap_or(project.repo_url);
        let tracker = Tracker::of(&project)?;
        Some(Run {
            id,
            stage,
            settings: RunSettings::stored(run_settings),
            branch,
            port,
            worktree: worktree_of(self, project.id, &tracker, number, stage),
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

    /// Gives a paused run its next agents, on free farmhands: at least one, and the rest wait.
    fn start_retry(&self, run: &Run) -> Result<Vec<Again>, Failure> {
        let unfinished = self.unfinished(run);
        let planting = self.planting.lock().unwrap();
        let chores = self.chores.lock().unwrap();
        if let Some(chore) = chores.get(&(run.project.id, run.number)) {
            return Err(chore.in_the_way());
        }
        let busy = self.busy_with(&planting, &chores);
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction().map_err(not_stored)?;
        if !take_paused(&tx, run.id).map_err(not_stored)? {
            return Err(not_now());
        }
        // A refusal rolls back, so the run stays paused.
        let farmhands = self.free_farmhands(&busy, unfinished.len());
        if farmhands.is_empty() {
            return Err(all_busy());
        }
        let mut farmhands = farmhands.into_iter();
        let stored = || {
            let mut started = vec![];
            for place in unfinished {
                let before = &run.agents[place];
                // An agent that was interrupted or asking had not failed. A session holds something
                // once one of its agents began, and an agent shares it only with those it resumed.
                let sql =
                    "SELECT asking IS NOT NULL OR interrupted IS NOT NULL AND (unread_prompt IS NULL
                        OR EXISTS (SELECT 1 FROM agents e
                            WHERE e.session_id = a.session_id AND e.id < a.id)), unread_prompt
                     FROM agents a WHERE id = ?1";
                let (resume, unread): (bool, Option<String>) =
                    tx.query_row(sql, [before.id], |r| Ok((r.get(0)?, r.get(1)?)))?;
                let resume = resume && run.stage != Stage::Setup;
                let session_id = if resume {
                    before.session_id.clone()
                } else {
                    new_uuid(&tx)?
                };
                let farmhand = farmhands.next();
                add_agent(&tx, run.id, run.stage, place, &session_id, farmhand)?;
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
            Ok(started)
        };
        stored().map_err(not_stored)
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
        tx.execute(PAUSED_HOLD_NO_FARMHAND, [])?;
        if let Some((reason, body)) = notice {
            let asker = run.asker(run.agents[0].id);
            inbox::insert_notice(&tx, &asker, reason.name(), body)?;
        }
        tx.commit()?;
        self.freed_farmhands.lock().unwrap().extend(run.farmhands());
        Ok(())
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
            let asker = run.asker(run.agents[0].id);
            inbox::insert_notice(&tx, &asker, RUN_FINISHED, summary)?;
        }
        tx.commit()?;
        self.freed_farmhands.lock().unwrap().extend(run.farmhands());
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

/// Names the repo too: a run outlives a change of its project's Tracker URL.
fn worktree_of(
    state: &AppState,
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
    let name = format!("{kind}-{project}-{tracker}-{number}");
    state.data_dir.join("worktrees").join(name)
}

impl AppState {
    /// Each folder that `worktree_of` named for the project, as a removal blocker. From the folders
    /// alone, so one of an earlier Tracker URL or of a triage counts too.
    pub fn worktree_folders(&self, project: i64) -> Vec<String> {
        let folders = std::fs::read_dir(self.data_dir.join("worktrees"));
        let mut found: Vec<String> = folders
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|folder| {
                let name = folder.file_name().into_string().ok()?;
                let rest = name
                    .strip_prefix("work-")
                    .or_else(|| name.strip_prefix("triage-"))?;
                let rest = rest.strip_prefix(&format!("{project}-"))?;
                let number = rest.rsplit('-').next()?;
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

/// A plain folder is none, also inside another repository: there the prefix is not empty.
async fn is_worktree(folder: &Path) -> bool {
    let folder = folder.to_string_lossy();
    let prefix = run_command("git", &["-C", &folder, "rev-parse", "--show-prefix"]).await;
    prefix.is_ok_and(|prefix| prefix.trim().is_empty())
}

/// Detached with no `branch`. An `earlier` run's branch goes on from the clone, or else from the
/// remote. With neither, and for a first run, the branch starts at the remote's default branch.
/// Returns whether the branch is new in the clone.
async fn cut_worktree(
    clone_path: &str,
    worktree: &Path,
    branch: Option<&str>,
    earlier: bool,
) -> Result<bool, String> {
    let path = worktree.to_string_lossy();
    if worktree.exists() {
        tokio::fs::remove_dir_all(worktree)
            .await
            .map_err(|e| format!("could not remove the old worktree: {e}"))?;
    }
    // Git may still have the old worktree on record. `add --force` would pass over that, but over
    // its refusal to check out one branch in two worktrees as well.
    let _ = git(clone_path, &["worktree", "remove", "--force", &path]).await;
    let branch_existed = match branch {
        Some(branch) => {
            let list = ["-C", clone_path, "branch", "--list", branch];
            !run_command("git", &list).await?.is_empty()
        }
        None => false,
    };
    let mut source = "HEAD".to_string();
    if let Some(branch) = branch.filter(|_| earlier) {
        if branch_existed {
            let added = git(clone_path, &["worktree", "add", &path, branch]).await;
            if added.is_err() && worktree.exists() {
                remove_worktree(clone_path, worktree).await;
            }
            return added.map(|()| false);
        }
        let on_remote = format!("refs/heads/{branch}");
        let list = ["-C", clone_path, "ls-remote", "origin", &on_remote];
        if !run_command("git", &list).await?.is_empty() {
            source = on_remote;
        }
    }
    // A ref of its own: any other fetch in this clone rewrites FETCH_HEAD.
    let name = worktree.file_name().unwrap_or_default().to_string_lossy();
    let head = format!("refs/agents_farm/{name}");
    let fetched = format!("+{source}:{head}");
    git(clone_path, &["fetch", "--quiet", "origin", &fetched]).await?;
    let mut add = vec!["worktree", "add"];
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
    added.map(|()| true)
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

async fn start_run(
    state: Arc<AppState>,
    project_id: i64,
    number: i64,
    start: Start,
) -> Result<Json<Value>, Failure> {
    let project = state
        .project(project_id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    let tracker = Tracker::of(&project)
        .ok_or_else(|| refuse(StatusCode::INTERNAL_SERVER_ERROR, "unreadable tracker URL"))?;
    start.settings.check(&project.settings)?;
    let planting = state.take_farmhand(project_id, number, start.stage)?;
    // A task of its own: a closed browser tab must not cut the tracker writes in half.
    let starting = tokio::spawn(async move {
        // Before the refresh, which gives any work item a plot.
        let kept = poll::kept(&state, project_id);
        poll::refresh(&state, project_id);
        let result = prepare_run(&state, project, tracker, number, &kept, start, planting).await;
        state.planting.lock().unwrap().remove(&(project_id, number));
        if result.is_err() {
            let farmhand = planting.farmhand;
            state.freed_farmhands.lock().unwrap().push(farmhand);
        }
        poll::refresh(&state, project_id);
        result.map(|run| {
            let id = run.id;
            let turns = first_turns(&state, &run);
            launch(&state, run, turns);
            Json(json!({"run": id}))
        })
    });
    starting
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))
}

/// Cuts the worktree or takes up the kept one, makes the tracker writes and stores the run. A
/// failure undoes all of it.
async fn prepare_run(
    state: &AppState,
    mut project: Project,
    tracker: Tracker,
    number: i64,
    on_board: &[i64],
    mut start: Start,
    planting: Planting,
) -> Result<Run, Failure> {
    let stage = start.stage;
    let failed = |e: String| refuse(StatusCode::BAD_GATEWAY, e);
    let triages = stage == Stage::Triage;
    let read_startable = async || {
        let item = tracker.read_one(number, on_board).await.map_err(failed)?;
        item.filter(|item| item.can_start(triages)).ok_or_else(|| {
            let done = if triages { "triaged" } else { "worked on" };
            let message = format!("#{number} cannot be {done} in its present state");
            refuse(StatusCode::CONFLICT, message)
        })
    };
    let mut item = read_startable().await?;
    let worktree = worktree_of(state, project.id, &tracker, number, stage);
    let earlier = if triages {
        None
    } else {
        state.last_working_run(project.id, number)
    };
    let kept = !triages && worktree.exists();
    if kept && (earlier.is_none() || !is_worktree(&worktree).await) {
        let path = worktree.display();
        let message = format!(
            "{path} is not a git worktree of an earlier run, and it may hold work. Move or remove it before you start a run"
        );
        return Err(refuse(StatusCode::CONFLICT, message));
    }
    let in_kept = earlier.as_ref().filter(|_| kept);
    // One whose setup never got done is set up as the project has it now: the old way may be broken.
    let set_up =
        in_kept.is_some_and(|run| run.stage != Stage::Setup && !state.is_partly_torn_down(run.id));
    if let Some(Run { project: of, .. }) = in_kept {
        project.clone_path.clone_from(&of.clone_path);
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
    let new_branch = if kept {
        false
    } else {
        cut_worktree(&project.clone_path, &worktree, branch, earlier.is_some())
            .await
            .map_err(failed)?
    };
    let mut written = StartWrites::default();
    let started = async {
        // Again, since the fetch before the cut can take long enough for someone to take the item.
        item = read_startable().await?;
        let writes = tracker.start_writes(&item, triages, &mut written);
        writes.await.map_err(failed)?;
        let id = state
            .add_run(
                &project,
                number,
                &start,
                work.as_ref(),
                written.claimed,
                planting,
            )
            .map_err(|e| failed(format!("could not store the run: {e}")))?;
        let unreadable = || failed("could not read the stored run".into());
        let run = state.run(id).ok_or_else(unreadable)?;
        if !triages && let Err(e) = state.leave_merges_behind(&run, &item).await {
            eprintln!("could not store the merges before run {id}: {e}");
        }
        Ok(run)
    }
    .await;
    match started {
        Ok(run) => Ok(run),
        Err(e) => {
            tracker.undo_start(&item, &written).await;
            if !kept {
                let branch = branch.filter(|_| new_branch);
                undo_cut(&project.clone_path, &worktree, branch).await;
            }
            Err(e)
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
    let instructions =
        stages::instructions(&run.settings.instruction_files, &run.project.clone_path);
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

/// Runs all turns at once, as far as they have farmhands. Each other one takes over the farmhand of
/// a turn that ended. A halt reaches every live agent and lands in `halts`.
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
    let start = |at_work: &mut JoinSet<_>, turn: Turn, farmhand: Option<i64>| {
        let (state, run, mut halted) = (state.clone(), run.clone(), halted.clone());
        at_work.spawn(async move {
            let on_halt = async {
                if halted.wait_for(|halted| *halted).await.is_err() {
                    std::future::pending().await
                }
            };
            (farmhand, run_agent(&state, &run, &turn, on_halt).await)
        });
    };
    let mut waiting = VecDeque::new();
    for turn in turns {
        let farmhand = run.agents[turn.place].farmhand;
        // The script of a chore needs none.
        if farmhand.is_some() || run.stage.is_chore() {
            start(&mut at_work, turn, farmhand);
        } else {
            waiting.push_back(turn);
        }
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
        let (farmhand, outcome) =
            ended.unwrap_or_else(|e| (None, failed(format!("the agent's task ended: {e}"))));
        outcomes.push(outcome);
        if !halts.is_empty() {
            continue;
        }
        if let Some(turn) = waiting.pop_front() {
            let agent = run.agents[turn.place].id;
            if let Err(e) = state.hand_over(farmhand, agent) {
                eprintln!("could not store the farmhand of agent {agent}: {e}");
            }
            start(&mut at_work, turn, farmhand);
            poll::refresh(state, run.project.id);
        }
    }
    for turn in waiting {
        outcomes.push(paused_before_it_began(state, run, &turn));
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
        let next = run.stage.next(&state.review_of(&run));
        let next = next.filter(|_| outcome.status == Status::Done);
        let Some(next) = next.filter(|_| !halts.iter().any(|h| h.stop)) else {
            break outcome;
        };
        if run.stage == Stage::DraftPr {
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
                    let file = AgentFiles::of(&state, run.id, run.agents[0].id).outcome;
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
        run.tracker.release(run.number).await?;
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
    let item = run.tracker.read_one(run.number, &[run.number]).await?;
    Ok(item.is_some_and(|i| !i.ready_tags().is_empty()))
}

/// Ends the live agents of a run and waits until the run is stored. `None` when no agent is live.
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

fn all_busy() -> Failure {
    let message = format!("all {FARMHAND_LIMIT} farmhands are busy");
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
    let again = state.start_retry(&before)?;
    let run = run_or_404(&state, id)?;
    let turn = |again: Again| {
        let mut prompt = if let Some(unread) = again.unread {
            unread
        } else if again.resume {
            CONTINUE.into()
        } else {
            let ended = state.outcome_of(id, before.agents[again.place].id);
            stage_prompt(&state, &run, again.place) + &stages::retry(ended)
        };
        if !note.trim().is_empty() {
            prompt += &format!("\n\nThe dev's note:\n{}\n", note.trim());
        }
        Turn {
            place: again.place,
            prompt,
            resume: again.resume,
        }
    };
    let turns = again.into_iter().map(turn).collect();
    let project = run.project.id;
    launch(&state, run, turns);
    poll::refresh(&state, project);
    Ok(Json(json!({})))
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
    let commands = state.start_setup(&mut run)?;
    poll::refresh(&state, run.project.id);
    tokio::spawn(run_setup_again(state, run, commands));
    Ok(Json(json!({})))
}

/// Returns the dev's halts too, which wait for their answer.
async fn run_chore(
    state: &Arc<AppState>,
    chore: &Arc<Run>,
    mut commands: mpsc::UnboundedReceiver<Halt>,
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

async fn run_setup_again(
    state: Arc<AppState>,
    setup: Run,
    commands: mpsc::UnboundedReceiver<Halt>,
) {
    let setup = Arc::new(setup);
    let (outcome, halts) = run_chore(&state, &setup, commands).await;
    if !matches!(outcome.status, Status::Done | Status::Interrupted) {
        let db = state.db.lock().unwrap();
        let body = &outcome.summary;
        let asker = setup.asker(setup.agents[0].id);
        if let Err(e) = inbox::insert_notice(&db, &asker, SETUP_FAILED, body) {
            eprintln!("could not store the failed setup of run {}: {e}", setup.id);
        }
    }
    // A Stop is for the run too, as long as that one is not over.
    let stops = halts.iter().any(|h| h.stop)
        && take_paused(&state.db.lock().unwrap(), setup.id).unwrap_or(false);
    let result = if stops && let Some(run) = state.run(setup.id) {
        stop_run(&state, &run, None).await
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
    let outcome = serde_json::from_slice(&written).and_then(|mut written: Value| {
        // Only the read-only stages have findings. The agent may use the name for something else.
        if let Some(fields) = written.as_object_mut() {
            fields.remove("findings");
        }
        serde_json::from_value::<Outcome>(written)
    });
    let outcome = outcome.map_err(|e| format!("the agent's outcome file is not valid: {e}"))?;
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
                worktree: &run.worktree,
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
        assert_eq!(next_farmhands(&[], &[], 1), [0]);
        assert_eq!(next_farmhands(&busy(0..3), &[], 1), [3]);
        assert_eq!(next_farmhands(&busy(0..3), &[7, 5], 1), [5]);
        assert_eq!(next_farmhands(&busy(0..3), &[7, 5, 7], 4), [7, 5, 3, 4]);
        assert_eq!(next_farmhands(&busy(0..10), &[], 3), [10, 11]);
        assert!(next_farmhands(&busy(0..12), &[], 1).is_empty());
    }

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
    fn a_session_id_is_a_version_4_uuid() {
        assert_eq!(
            uuid_v4("00112233445566778899aabbccddeeff"),
            "00112233-4455-4677-8899-aabbccddeeff"
        );
    }
}
