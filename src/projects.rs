use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::pin::pin;
use std::process::{Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, Params, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::process::{Child, Command};
use tokio::sync::{Notify, broadcast, mpsc};
use tokio::task::JoinSet;
use tokio::time::timeout;

use crate::azure::{self, Board, Scope};
use crate::branch;
use crate::farmhands::Line;
use crate::feedback::{self, Message};
use crate::filters;
use crate::inbox::{self, Asked};
use crate::plots::Plots;
use crate::poll::{self, PollResult, Tracker};
use crate::processes::{kill_tree, start_time};
use crate::runs::{self, Chore, Halt, Planting};
use crate::settings::{self, FACTORY_ID};
use crate::tracker_writes;
use crate::work_items::State as LocalState;

static TRACKER_TIMEOUT: LazyLock<Duration> = LazyLock::new(|| {
    Duration::from_millis(crate::env_or("AGENTS_FARM_TRACKER_TIMEOUT_MS", 60_000))
});

/// Long, since the first fetch of a stale clone can be slow.
static GIT_TIMEOUT: LazyLock<Duration> =
    LazyLock::new(|| Duration::from_millis(crate::env_or("AGENTS_FARM_GIT_TIMEOUT_MS", 300_000)));

// Lock order: saving, turn, polls, planting, asked or listeners, chores, moving, line, then db or
// halts, then removing. The drop of a `Farmhand` locks line and db.
pub struct AppState {
    pub db: Mutex<Connection>,
    pub data_dir: PathBuf,
    /// Two factories can share a clone and hold it under the same project id, so the names of
    /// their worktrees carry this id. Made once per data folder.
    pub factory_id: String,
    pub changes: broadcast::Sender<()>,
    /// Agent events as JSON. A slow reader misses some: the stream log holds them all.
    pub transcript: broadcast::Sender<String>,
    pub polls: Mutex<BTreeMap<i64, PollResult>>,
    /// Ends a project's wait for its next poll.
    pub repoll: Mutex<BTreeMap<i64, Arc<Notify>>>,
    /// Each run start whose tracker writes are still on their way, by project and work item.
    pub planting: Mutex<BTreeMap<(i64, i64), Planting>>,
    /// The same for each move, with the state it leads to once that is known.
    pub moving: Mutex<BTreeMap<(i64, i64), Option<LocalState>>>,
    /// Each worktree setup that the dev runs again and each teardown, by project and work item.
    pub chores: Mutex<BTreeMap<(i64, i64), Chore>>,
    /// The projects whose removal has begun or is done. No id comes back, so none has to leave.
    pub removing: Mutex<BTreeSet<i64>>,
    /// Held while a project is stored and its polls follow, so that no other save comes in between.
    saving: Mutex<()>,
    /// Who has a farmhand and who waits for one.
    pub line: Mutex<Line>,
    /// Held by an un-plant, so that the run's turn does not come in the middle of it.
    pub turn: tokio::sync::Mutex<()>,
    /// The highest farmhand limit that the dev can set.
    pub max_farmhands: i64,
    /// By agent and request id.
    pub asked: Mutex<BTreeMap<(i64, String), Asked>>,
    /// Ends the live agents of a run, by run.
    pub halts: Mutex<BTreeMap<i64, mpsc::UnboundedSender<Halt>>>,
    /// Takes the dev's feedback to the live agent of a run, by run.
    // shortcut: one agent per run, so none in Review, until feedback names the agent it is for.
    pub listeners: Mutex<BTreeMap<i64, mpsc::UnboundedSender<Message>>>,
    pub poll_interval: Duration,
    /// How long an agent gets to end after Pause or Stop, before it is killed.
    pub grace: Duration,
    /// What the pages are told. Only `tracker_writes::watch` sets it, so they hear of every change.
    pub tracker_writes: AtomicBool,
}

impl AppState {
    pub fn new(
        mut db: Connection,
        data_dir: PathBuf,
        poll_interval: Duration,
        grace: Duration,
        max_farmhands: i64,
    ) -> Arc<AppState> {
        // Now, since a value that cannot be read must end the start, not the first poll.
        LazyLock::force(&TRACKER_TIMEOUT);
        LazyLock::force(&GIT_TIMEOUT);
        db.execute_batch(runs::TABLES).expect("create run tables");
        settings::create(&db).expect("create settings table");
        let factory_id = settings::get(&db, FACTORY_ID);
        db.execute_batch(runs::teardown::TABLE)
            .expect("create merges table");
        db.execute_batch(inbox::TABLE).expect("create inbox table");
        db.execute_batch(feedback::TABLE)
            .expect("create feedback table");
        db.execute_batch(filters::TABLE)
            .expect("create filters table");
        // For a file from before agents had farmhands. On any other file the column is there.
        let _ = db.execute("ALTER TABLE agents ADD COLUMN farmhand INTEGER", []);
        // The same for a file from before runs knew their Tracker URL.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN tracker_url TEXT", []);
        // And for one from before Notices and Retry stage.
        let _ = db.execute("ALTER TABLE agents ADD COLUMN asking INTEGER", []);
        let _ = db.execute("ALTER TABLE agents ADD COLUMN interrupted INTEGER", []);
        let _ = db.execute("ALTER TABLE agents ADD COLUMN unread_prompt TEXT", []);
        let _ = db.execute("ALTER TABLE inbox ADD COLUMN reason TEXT", []);
        // And for one from before working runs.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN branch TEXT", []);
        let _ = db.execute("ALTER TABLE runs ADD COLUMN settings TEXT", []);
        let _ = db.execute("ALTER TABLE runs ADD COLUMN planted INTEGER", []);
        let _ = db.execute("ALTER TABLE runs ADD COLUMN clone_path TEXT", []);
        let _ = db.execute("ALTER TABLE runs ADD COLUMN repo_url TEXT", []);
        let _ = db.execute("ALTER TABLE projects ADD COLUMN settings TEXT", []);
        // And for one from before Azure DevOps projects.
        let _ = db.execute("ALTER TABLE projects ADD COLUMN scope TEXT", []);
        // And for one from before run settings.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN run_settings TEXT", []);
        // And for one from before worktrees had a port.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN port INTEGER", []);
        // And for one from before a stage had several agents.
        let place = "ALTER TABLE agents ADD COLUMN place INTEGER NOT NULL DEFAULT 0";
        let _ = db.execute(place, []);
        // And for one from before the waiting line.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN requested_at INTEGER", []);
        let _ = db.execute("ALTER TABLE runs ADD COLUMN note TEXT", []);
        // And for one from before restart recovery.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN begun TEXT", []);
        let _ = db.execute("ALTER TABLE runs ADD COLUMN teardown_asked INTEGER", []);
        // And for one from before clips.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN clip TEXT", []);
        // And for one from before an outside edit stopped a run.
        let seen = "ALTER TABLE runs ADD COLUMN seen_not_for_human INTEGER";
        let _ = db.execute(seen, []);
        let _ = db.execute("ALTER TABLE runs ADD COLUMN stopped_by TEXT", []);
        // And for one from before rework runs.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN rework TEXT", []);
        // And for one from before Proposed replies.
        let _ = db.execute("ALTER TABLE inbox ADD COLUMN thread TEXT", []);
        let _ = db.execute("ALTER TABLE inbox ADD COLUMN url TEXT", []);
        let _ = db.execute("ALTER TABLE inbox ADD COLUMN reply TEXT", []);
        let _ = db.execute("ALTER TABLE inbox ADD COLUMN posting TEXT", []);
        // And for one from before a cut-off teardown dealt with its branch.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN removal TEXT", []);
        // And for one from before projects of several repositories shared a tracker.
        let _ = db.execute("ALTER TABLE projects ADD COLUMN repo_id TEXT", []);
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS projects (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                name TEXT NOT NULL,
                tracker TEXT NOT NULL,
                tracker_url TEXT NOT NULL,
                clone_path TEXT NOT NULL,
                repo_url TEXT NOT NULL,
                settings TEXT,
                scope TEXT,
                repo_id TEXT
            );
            CREATE TABLE IF NOT EXISTS plots (
                project_id INTEGER NOT NULL,
                position INTEGER NOT NULL,
                work_item INTEGER,
                PRIMARY KEY (project_id, position)
            )",
        )
        .expect("create tables");
        never_reuse_ids(&mut db).expect("rebuild the tables whose ids SQLite could reuse");
        db.execute_batch(runs::AGENTS_BY_RUN)
            .expect("index the agents");
        db.execute_batch(runs::RUNS_BY_TRACKER)
            .expect("tie runs to their tracker");
        db.execute(runs::PAUSED_HOLD_NO_FARMHAND, [])
            .expect("free the farmhands of paused runs");
        runs::clip::give_up_on_cut_off_posts(&db).expect("give up on cut off clip posts");
        runs::reply::doubt_cut_off_posts(&db).expect("doubt cut off posts of replies");
        Arc::new(AppState {
            db: Mutex::new(db),
            data_dir,
            factory_id: factory_id.expect("read the factory id"),
            changes: broadcast::channel(16).0,
            transcript: broadcast::channel(1024).0,
            polls: Mutex::default(),
            repoll: Mutex::default(),
            planting: Mutex::default(),
            moving: Mutex::default(),
            chores: Mutex::default(),
            removing: Mutex::default(),
            saving: Mutex::default(),
            line: Mutex::default(),
            turn: tokio::sync::Mutex::default(),
            max_farmhands,
            asked: Mutex::default(),
            halts: Mutex::default(),
            listeners: Mutex::default(),
            poll_interval,
            grace,
            tracker_writes: tracker_writes::are_on().into(),
        })
    }

    pub fn start_polls(self: &Arc<Self>) {
        for project in self.list() {
            match Tracker::of(&project) {
                Some(tracker) => poll::start(self, project.id, tracker),
                None => eprintln!("project {} has an unreadable tracker URL", project.id),
            }
        }
    }

    /// Every row of a query that only a bug can make fail. `read` must not use the database.
    pub fn rows<T>(
        &self,
        sql: &str,
        params: impl Params,
        read: impl FnMut(&Row) -> rusqlite::Result<T>,
    ) -> Vec<T> {
        let db = self.db.lock().unwrap();
        let mut stmt = db.prepare(sql).unwrap();
        stmt.query_map(params, read)
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    pub fn tracker(&self, id: i64) -> Option<Tracker> {
        Tracker::of(&self.project(id)?)
    }

    pub fn plots(&self, project_id: i64) -> Plots {
        let plots = self.rows(
            "SELECT work_item FROM plots WHERE project_id = ?1 ORDER BY position",
            [project_id],
            |r| r.get(0),
        );
        if plots.is_empty() { vec![None] } else { plots }
    }

    pub fn save_plots(&self, project_id: i64, plots: &[Option<i64>]) -> rusqlite::Result<()> {
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        tx.execute("DELETE FROM plots WHERE project_id = ?1", [project_id])?;
        for (position, work_item) in plots.iter().enumerate() {
            tx.execute(
                "INSERT INTO plots (project_id, position, work_item) VALUES (?1, ?2, ?3)",
                params![project_id, position as i64, work_item],
            )?;
        }
        tx.commit()
    }

    pub fn snapshot(&self) -> String {
        let polls = self.polls.lock().unwrap().clone();
        let holds = self.holds(&polls);
        let polls: BTreeMap<i64, PollResult> = polls
            .into_iter()
            .map(|(id, poll)| (id, poll.with_runs(self, &holds, id)))
            .collect();
        json!({
            "farm": {
                "projects": self.list(),
                "polls": polls,
                "farmhands": {"limit": self.farmhand_limit(), "busy": self.busy_farmhands()},
            },
            "inbox": self.inbox(),
            "trackerWrites": self.tracker_writes.load(Ordering::Relaxed),
            "runDefaults": self.run_defaults(),
            "maxFarmhands": self.max_farmhands,
            "tabTitlePrefix": self.tab_title_prefix(),
            "hideOthers": self.hides_others(),
            "filters": self.filters(),
        })
        .to_string()
    }

    pub fn project(&self, id: i64) -> Option<Project> {
        self.list().into_iter().find(|p| p.id == id)
    }

    pub fn list(&self) -> Vec<Project> {
        self.rows(
            "SELECT id, name, tracker, tracker_url, clone_path, repo_url, settings, scope, repo_id
             FROM projects ORDER BY id",
            [],
            |r| {
                Ok(Project {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    tracker: r.get(2)?,
                    tracker_url: r.get(3)?,
                    clone_path: r.get(4)?,
                    repo_url: r.get(5)?,
                    settings: Settings::stored(r.get(6)?),
                    scope: Scope::stored(r.get(7)?),
                    repo_id: r.get(8)?,
                })
            },
        )
    }

    /// Runs before each poll, for a project whose saves did not learn it. The link of an Azure DevOps
    /// pull request names its repository only by id, so a project has to know its own once one of
    /// another repository reads the same tracker.
    pub async fn learn_repository(&self, id: i64) {
        let projects = self.list();
        let Some(project) = projects.iter().find(|p| p.id == id) else {
            return;
        };
        let (tracker_url, repo_url) = (&project.tracker_url, &project.repo_url);
        if (projects.iter()).any(|p| p.shares_tracker_from_another_repo(tracker_url, repo_url)) {
            self.ask_repository(project).await;
        }
    }

    /// Before a save puts a project on this tracker, so that the others hold their work items from its
    /// first moment on. Side by side, so it takes no longer than one call may.
    async fn learn_repositories_beside(
        self: &Arc<Self>,
        id: Option<i64>,
        tracker_url: &str,
        repo_url: &str,
    ) {
        let mut calls = JoinSet::new();
        for project in self.list() {
            if Some(project.id) != id
                && project.shares_tracker_from_another_repo(tracker_url, repo_url)
            {
                let state = self.clone();
                calls.spawn(async move { state.ask_repository(&project).await });
            }
        }
        calls.join_all().await;
    }

    async fn ask_repository(&self, project: &Project) {
        let id = project.id;
        let repo = azure::Repo::of(&project.repo_url).filter(|_| project.repo_id.is_none());
        let Some(repo) = repo else { return };
        let learned = repo.id().await.and_then(|repo_id| {
            // A save during the call can have given the project another repository.
            let store = "UPDATE projects SET repo_id = ?1 WHERE id = ?2 AND repo_url = ?3";
            let store =
                (self.db.lock().unwrap()).execute(store, params![repo_id, id, project.repo_url]);
            store.map_err(|e| e.to_string())
        });
        match learned {
            Ok(_) => poll::refresh(self, id),
            Err(e) => eprintln!("could not read the id of the repository of project {id}: {e}"),
        }
    }

    /// Projects of two repositories can read one scope: a run holds its work item. See `holds`.
    fn check_tracker_is_free(
        &self,
        id: Option<i64>,
        input: &ProjectInput,
        repo_url: &str,
    ) -> Result<(), Failure> {
        let reads_it = |p: &Project| {
            Some(p.id) != id
                && p.repo_url.eq_ignore_ascii_case(repo_url)
                && p.tracker_url.eq_ignore_ascii_case(&input.tracker_url)
                && p.scope.overlaps(&input.scope)
        };
        let Some(other) = self.list().into_iter().find(reads_it) else {
            return Ok(());
        };
        let what = match input.tracker.as_str() {
            "github" => "this Tracker URL",
            _ => "work items under this area path",
        };
        let message = format!("The project {} already reads {what}", other.name);
        Err(refuse(StatusCode::CONFLICT, message))
    }

    /// With no id, SQLite gives the project a new one. The polls go on with what is stored.
    fn save(
        self: &Arc<Self>,
        id: Option<i64>,
        mut input: ProjectInput,
        repo_url: String,
        repo_id: Option<String>,
    ) -> Result<Project, Failure> {
        let _saving = self.saving.lock().unwrap();
        // Again, since another save can have ended during this one's auth check.
        self.check_tracker_is_free(id, &input, &repo_url)?;
        let old = id.and_then(|id| self.project(id));
        // Both trackers ignore case in these names, so the stored spelling stays.
        if let Some(old) = &old
            && old.tracker_url.eq_ignore_ascii_case(&input.tracker_url)
        {
            input.tracker_url = old.tracker_url.clone();
            let [was, is] = [&old.scope, &input.scope].map(|s| s.area_path.to_lowercase());
            if was == is {
                input.scope.area_path = old.scope.area_path.clone();
            }
        }
        // Held until the project is stored, so that no run begins to start in the clone that it leaves.
        let planting = self.planting.lock().unwrap();
        // As paths, since a slash at the end makes no other folder.
        if let Some(old) = &old
            && Path::new(&old.clone_path) != Path::new(&input.clone_path)
        {
            let starting = planting.keys().filter(|(project, _)| *project == old.id);
            let mut blockers: Vec<String> = starting
                .map(|(_, number)| format!("a run on #{number} is starting"))
                .collect();
            blockers.extend(self.worktree_folders(old.id));
            if !blockers.is_empty() {
                let message = format!(
                    "The clone path cannot be changed yet: {}",
                    blockers.join("; ")
                );
                return Err(refuse(StatusCode::CONFLICT, message));
            }
        }
        let ProjectInput {
            name,
            tracker,
            tracker_url,
            clone_path,
            settings,
            scope,
        } = input;
        let same_repo = |p: &&Project| p.repo_url.eq_ignore_ascii_case(&repo_url);
        let known = old.as_ref().filter(same_repo);
        let repo_id = repo_id.or_else(|| known?.repo_id.clone());
        let db = self.db.lock().unwrap();
        // With the lock held, since this would bring back a project that is gone.
        id.map_or(Ok(()), |id| self.check_not_removing(id))?;
        db.execute(
            "INSERT OR REPLACE INTO projects
                (id, name, tracker, tracker_url, clone_path, repo_url, settings, scope, repo_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                id,
                name,
                tracker,
                tracker_url,
                clone_path,
                repo_url,
                json!(settings).to_string(),
                json!(scope).to_string(),
                repo_id
            ],
        )
        .unwrap();
        let project = Project {
            id: db.last_insert_rowid(),
            name,
            tracker,
            tracker_url,
            clone_path,
            repo_url,
            settings,
            scope,
            repo_id,
        };
        drop(db);
        drop(planting);
        let was = old.as_ref().and_then(Tracker::of);
        match (old, Tracker::of(&project)) {
            (None, Some(tracker)) => poll::start(self, project.id, tracker),
            (Some(old), Some(tracker)) if was.as_ref() != Some(&tracker) => {
                let keep_plots = old.tracker_url == project.tracker_url
                    && old.scope.area_path == project.scope.area_path;
                poll::reset(self, project.id, tracker, keep_plots);
            }
            _ => {}
        }
        // A new repository or tracker can take work items out of the other projects, or let them go.
        poll::refresh(self, project.id);
        Ok(project)
    }
}

/// For a file from before a project could be removed. Without AUTOINCREMENT a new project or run could
/// get the id of a removed one, and with it a poll or a run folder that is left over. The rebuild
/// drops the indexes of a table, so they are created after this.
fn never_reuse_ids(db: &mut Connection) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    for table in ["projects", "runs", "agents"] {
        let schema = "SELECT sql FROM sqlite_schema WHERE type = 'table' AND name = ?1";
        let schema: String = tx.query_row(schema, [table], |r| r.get(0))?;
        if schema.contains("AUTOINCREMENT") {
            continue;
        }
        // The file's own schema, so every column is there and in the same order.
        let schema = schema.replacen("PRIMARY KEY", "PRIMARY KEY AUTOINCREMENT", 1);
        tx.execute_batch(&format!(
            "ALTER TABLE {table} RENAME TO old_{table};
            {schema};
            INSERT INTO {table} SELECT * FROM old_{table};
            DROP TABLE old_{table};"
        ))?;
    }
    tx.commit()
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Variable {
    pub name: String,
    pub value: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum EntryKind {
    Script,
    Skill,
}

/// A project's own way to set up a worktree, or to tear one down.
#[derive(Serialize, Deserialize, Clone)]
pub struct WorktreeEntry {
    pub kind: EntryKind,
    /// The path of a script relative to the clone, or a skill without its slash.
    pub name: String,
    /// Of a script only, as a shell reads them.
    #[serde(default)]
    pub arguments: String,
}

impl WorktreeEntry {
    /// `None` is one that was left blank. `used_for` is setup or teardown.
    fn checked(mut self, used_for: &str) -> Result<Option<WorktreeEntry>, String> {
        self.name = self.name.trim().into();
        self.arguments = self.arguments.trim().into();
        match self.kind {
            EntryKind::Script => check_in_clone(&format!("{used_for} script"), &self.name)?,
            EntryKind::Skill => self.name = skill_name(&self.name)?,
        }
        Ok(Some(self).filter(|entry| !entry.name.is_empty()))
    }
}

/// Without its slash. Empty is one that was left blank.
fn skill_name(typed: &str) -> Result<String, String> {
    let name = typed.trim().trim_start_matches('/').trim();
    if name.contains(char::is_whitespace) {
        return Err(format!("{name:?} is not the name of one skill"));
    }
    Ok(name.into())
}

/// What a run starts from. A run keeps a copy, so an edit of its project does not reach it.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub quality_gate_commands: Vec<String>,
    pub branch_name_template: String,
    pub environment_variables: Vec<Variable>,
    /// Relative to the clone.
    pub instruction_files: Vec<String>,
    /// Relative to the clone, whose root is `.`.
    pub working_directories: Vec<String>,
    /// One of them. `None` only when there are none.
    pub default_working_directory: Option<String>,
    /// Without its slash. `None` leaves browser checks off in every run.
    pub browser_skill: Option<String>,
    pub worktree_setup: Option<WorktreeEntry>,
    /// A teardown takes the one that the project has by then, not the run's copy.
    pub worktree_teardown: Option<WorktreeEntry>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            quality_gate_commands: vec![],
            branch_name_template: branch::DEFAULT_TEMPLATE.into(),
            environment_variables: vec![],
            instruction_files: vec![],
            working_directories: vec![],
            default_working_directory: None,
            browser_skill: None,
            worktree_setup: None,
            worktree_teardown: None,
        }
    }
}

fn check_in_clone(what: &str, file: &str) -> Result<(), String> {
    let mut parts = Path::new(file).components();
    if parts.all(|part| matches!(part, Component::Normal(_))) {
        return Ok(());
    }
    Err(format!(
        "The {what} {file:?} must be a path inside the clone"
    ))
}

/// The real path of a folder of a clone or a worktree. `.` is `root` itself.
pub fn folder_in(root: &Path, folder: &str) -> Result<PathBuf, String> {
    let find =
        || Ok::<_, std::io::Error>((root.canonicalize()?, root.join(folder).canonicalize()?));
    let refused = |why: &str| format!("The folder {folder} {why} {}", root.display());
    let (real_root, real) = find().map_err(|_| refused("does not exist in"))?;
    let inside = real.strip_prefix(real_root);
    let inside = inside.map_err(|_| refused("leads out of"))?;
    // In any case, since the file system may ignore it.
    let is_gits = |part: Component| part.as_os_str().eq_ignore_ascii_case(".git");
    if inside.components().any(is_gits) {
        return Err(refused("belongs to git itself in"));
    }
    if !real.is_dir() {
        return Err(refused("is not a folder in"));
    }
    Ok(real)
}

impl Settings {
    /// `None` is a row from before there were settings.
    pub fn stored(json: Option<String>) -> Settings {
        json.and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    async fn checked(mut self) -> Result<Settings, String> {
        for command in &mut self.quality_gate_commands {
            *command = command.trim().into();
        }
        self.quality_gate_commands.retain(|c| !c.is_empty());
        self.branch_name_template = self.branch_name_template.trim().into();
        if self.branch_name_template.is_empty() {
            self.branch_name_template = branch::DEFAULT_TEMPLATE.into();
        }
        branch::check(&self.branch_name_template).await?;
        for variable in &mut self.environment_variables {
            variable.name = variable.name.trim().into();
            let Variable { name, value } = variable;
            if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
                return Err(format!("{name:?} cannot be an environment variable"));
            }
        }
        for (entry, used_for) in [
            (&mut self.worktree_setup, "setup"),
            (&mut self.worktree_teardown, "teardown"),
        ] {
            if let Some(given) = entry.take() {
                *entry = given.checked(used_for)?;
            }
        }
        if let Some(typed) = self.browser_skill.take() {
            self.browser_skill = Some(skill_name(&typed)?).filter(|name| !name.is_empty());
        }
        for file in &mut self.instruction_files {
            *file = file.trim().into();
            check_in_clone("instruction file", file)?;
        }
        let mut seen = BTreeSet::new();
        self.instruction_files
            .retain(|file| !file.is_empty() && seen.insert(file.clone()));
        Ok(self)
    }

    /// Apart from `checked`, since it looks for the folders in a clone that has to be one.
    fn check_working_directories(&mut self, clone_path: &str) -> Result<(), String> {
        let folders = &mut self.working_directories;
        folders.retain(|folder| !folder.is_empty());
        let mut seen = BTreeSet::new();
        for folder in folders.iter() {
            if folder != "." {
                check_in_clone("working directory", folder)?;
            }
            if !seen.insert(folder_in(Path::new(clone_path), folder)?) {
                return Err(format!(
                    "The working directory {folder} is in the list twice"
                ));
            }
        }
        let default = self.default_working_directory.take();
        self.default_working_directory = default
            .filter(|default| folders.contains(default))
            .or_else(|| folders.first().cloned());
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub tracker: String,
    pub tracker_url: String,
    pub clone_path: String,
    pub repo_url: String,
    #[serde(flatten)]
    pub settings: Settings,
    #[serde(flatten)]
    pub scope: Scope,
    /// Of an Azure DevOps repository. `None` until a save or a poll could read it.
    #[serde(skip)]
    pub repo_id: Option<String>,
}

impl Project {
    fn shares_tracker_from_another_repo(&self, tracker_url: &str, repo_url: &str) -> bool {
        self.tracker_url.eq_ignore_ascii_case(tracker_url)
            && !self.repo_url.eq_ignore_ascii_case(repo_url)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    name: String,
    tracker: String,
    tracker_url: String,
    clone_path: String,
    #[serde(flatten)]
    settings: Settings,
    #[serde(flatten)]
    scope: Scope,
}

pub type Failure = (StatusCode, Json<Value>);

pub fn refuse(status: StatusCode, message: impl Into<String>) -> Failure {
    (status, Json(json!({"error": message.into()})))
}

pub fn bad_request(message: impl Into<String>) -> Failure {
    refuse(StatusCode::BAD_REQUEST, message)
}

/// Splits a git remote or tracker URL into its host and `owner/repo` path.
/// Handles `https://host/o/r(.git)`, `ssh://git@host/o/r.git` and `git@host:o/r.git`.
pub fn host_and_path(url: &str) -> Option<(String, String)> {
    let url = url.trim();
    let (host, path) = match url.split_once("://") {
        Some((_, rest)) => rest.split_once('/')?,
        None => url.split_once('@')?.1.split_once(':')?,
    };
    let host = host.rsplit('@').next()?.to_lowercase();
    let host = host.split(':').next()?;
    // GitHub's SSH over the HTTPS port.
    let host = if host == "ssh.github.com" {
        "github.com"
    } else {
        host
    };
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (!host.is_empty() && !owner.is_empty() && !repo.is_empty() && parts.next().is_none())
        .then(|| (host.into(), format!("{owner}/{repo}")))
}

async fn origin_url(clone_path: &str) -> Result<String, Failure> {
    let get_url = ["-C", clone_path, "remote", "get-url", "origin"];
    let url = run_command("git", &get_url).await.map_err(|_| {
        bad_request(format!(
            "{clone_path} is not a git clone with an origin remote"
        ))
    })?;
    let locate = [
        "-C",
        clone_path,
        "rev-parse",
        "--show-prefix",
        "--show-toplevel",
    ];
    // Git fails here in a bare clone, which has no folder to be inside of.
    if let Ok(place) = run_command("git", &locate).await
        && let Some((prefix, root)) = place.trim_end().split_once('\n')
        && !prefix.is_empty()
    {
        return Err(bad_request(format!(
            "{clone_path} is a folder inside a git clone. Choose the root of the clone: {root}"
        )));
    }
    Ok(url.trim().to_string())
}

pub async fn run_command(program: &str, args: &[&str]) -> Result<String, String> {
    let ran = Command::new(program).args(args).output().await;
    output_of(program, ran)
}

/// For a program that changes nothing: it is killed when the caller stops waiting, as at a time limit.
pub async fn run_read_only(program: &str, args: &[&str]) -> Result<String, String> {
    let mut command = Command::new(program);
    let ran = command.args(args).kill_on_drop(true).output().await;
    output_of(program, ran)
}

/// Runs `gh` or `az`.
pub async fn run_tracker(program: &str, args: &[&str], input: &str) -> Result<String, String> {
    run_within(*TRACKER_TIMEOUT, program, args, input).await
}

pub async fn run_git_remote(clone_path: &str, args: &[&str]) -> Result<String, String> {
    let args = [&["-C", clone_path], args].concat();
    run_within(*GIT_TIMEOUT, "git", &args, "").await
}

/// A program that never answers would hold up its project for good, so it is killed.
async fn run_within(
    limit: Duration,
    program: &str,
    args: &[&str],
    input: &str,
) -> Result<String, String> {
    let spawned = spawn_piped(program, args);
    let pid = spawned.as_ref().ok().and_then(Child::id);
    let (program, input) = (program.to_string(), input.to_string());
    // A task of its own, so that the limit holds too when the caller stops waiting.
    let run = tokio::spawn(async move {
        // Before the first wait for it, since a program that ended keeps its id until then.
        let started = match pid {
            Some(pid) => timeout(limit, start_time(pid)).await.unwrap_or_default(),
            None => String::new(),
        };
        let mut answer = pin!(answer_of(&program, spawned, &input));
        if let Ok(answer) = timeout(limit, &mut answer).await {
            return answer;
        }
        // With its children: `git` starts `ssh`, and Homebrew's `az` is a shell around Python.
        if let Some(pid) = pid {
            kill_tree(pid, &started).await;
        }
        Err(format!(
            "{program} gave no answer within {limit:?}, so the factory ended it"
        ))
    });
    run.await.unwrap_or_else(|e| Err(e.to_string()))
}

/// `input` must fit a pipe's buffer, since it is written in one go before any output is read.
pub async fn run_with_input(program: &str, args: &[&str], input: &str) -> Result<String, String> {
    answer_of(program, spawn_piped(program, args), input).await
}

fn spawn_piped(program: &str, args: &[&str]) -> std::io::Result<Child> {
    Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
}

async fn answer_of(
    program: &str,
    spawned: std::io::Result<Child>,
    input: &str,
) -> Result<String, String> {
    let ran = async {
        let mut child = spawned?;
        if let Some(mut stdin) = child.stdin.take() {
            // A program that ends without reading says why on its own.
            let _ = stdin.write_all(input.as_bytes()).await;
        }
        child.wait_with_output().await
    };
    output_of(program, ran.await)
}

pub fn output_of(program: &str, ran: std::io::Result<Output>) -> Result<String, String> {
    let out = ran.map_err(|e| format!("could not run {program}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    match String::from_utf8_lossy(&out.stderr).trim() {
        "" => Err(format!("{program} failed with {}", out.status)),
        error => Err(error.into()),
    }
}

pub async fn gh(args: &[&str]) -> Result<String, String> {
    run_tracker("gh", args, "").await
}

/// Two read calls through `gh`: one against the tracker scope, one against the repo.
/// A failure is a warning, never a refusal to save.
pub async fn auth_check(tracker_repo: &str, origin_repo: &str) -> Option<String> {
    let tracker_args = [
        "issue",
        "list",
        "--repo",
        tracker_repo,
        "--state",
        "all",
        "--limit",
        "1",
        "--json",
        "number",
    ];
    let repo_args = ["repo", "view", origin_repo, "--json", "nameWithOwner"];
    let (tracker, repo) = tokio::join!(gh(&tracker_args), gh(&repo_args));
    let tracker = tracker
        .err()
        .map(|e| format!("Auth check failed for the tracker {tracker_repo}: {e}"));
    let repo = repo
        .err()
        .map(|e| format!("Auth check failed for the repo {origin_repo}: {e}"));
    let failures: Vec<String> = tracker.into_iter().chain(repo).collect();
    (!failures.is_empty()).then(|| failures.join(" "))
}

fn github_url(tracker_url: &str) -> Result<String, Failure> {
    let (host, repo) = host_and_path(tracker_url)
        .ok_or_else(|| bad_request("Tracker URL must look like https://github.com/owner/repo"))?;
    if host != "github.com" {
        return Err(bad_request(
            "A GitHub project's Tracker URL must be on github.com",
        ));
    }
    Ok(format!("https://{host}/{repo}"))
}

/// The `owner/repo` of the clone's origin.
fn github_origin(origin: &str) -> Result<String, Failure> {
    if azure::Repo::of(origin).is_some() {
        let message = "the clone's origin is on Azure DevOps but the tracker is on github.com";
        return Err(bad_request(message));
    }
    let (host, repo) = host_and_path(origin).ok_or_else(|| {
        bad_request("the clone's origin remote is not a URL the factory understands")
    })?;
    if host != "github.com" {
        return Err(bad_request(format!(
            "the clone's origin is on {host} but the tracker is on github.com"
        )));
    }
    Ok(repo)
}

async fn save(
    state: &Arc<AppState>,
    id: Option<i64>,
    mut input: ProjectInput,
) -> Result<Json<Value>, Failure> {
    input.name = input.name.trim().into();
    input.clone_path = input.clone_path.trim().into();
    if input.name.is_empty() {
        return Err(bad_request("Name is required"));
    }
    input.settings = input.settings.checked().await.map_err(bad_request)?;
    // One spelling per tracker, so an edit that only respells the URL does not count as a new one.
    input.tracker_url = match input.tracker.as_str() {
        "github" => {
            input.scope = Scope::default();
            github_url(&input.tracker_url)?
        }
        "azure_devops" => {
            input.scope = input.scope.checked().map_err(bad_request)?;
            let board = Board::of(&input.tracker_url, input.scope.clone());
            let form = "Tracker URL must look like https://dev.azure.com/organization/project";
            board.ok_or_else(|| bad_request(form))?.url()
        }
        other => return Err(bad_request(format!("unknown tracker {other:?}"))),
    };
    let tracker = Tracker::at(&input.tracker_url, &input.scope)
        .ok_or_else(|| bad_request("unreadable tracker URL"))?;
    let origin = origin_url(&input.clone_path).await?;
    let folders = input.settings.check_working_directories(&input.clone_path);
    folders.map_err(bad_request)?;
    // Not the remote as written: it can hold a token, and the SQLite file holds no secret.
    let (repo_url, repo_id, warning) = match &tracker {
        Tracker::GitHub(repo) => {
            let origin_repo = github_origin(&origin)?;
            let repo_url = format!("https://github.com/{origin_repo}");
            state.check_tracker_is_free(id, &input, &repo_url)?;
            let warning = auth_check(&repo.path(), &origin_repo).await;
            (repo_url, None, warning)
        }
        Tracker::AzureDevOps(board) => {
            let repo = azure::Repo::of(&origin).ok_or_else(|| {
                bad_request("the clone's origin is not a repo on Azure DevOps, but the tracker is")
            })?;
            let repo_url = repo.url();
            state.check_tracker_is_free(id, &input, &repo_url)?;
            let ((warning, repo_id), ()) = tokio::join!(
                azure::auth_check(board, &repo),
                state.learn_repositories_beside(id, &input.tracker_url, &repo_url)
            );
            (repo_url, repo_id, warning)
        }
    };
    let project = state.save(id, input, repo_url, repo_id)?;
    let _ = state.changes.send(());
    Ok(Json(json!({"project": project, "warning": warning})))
}

pub async fn add(
    State(state): State<Arc<AppState>>,
    Json(input): Json<ProjectInput>,
) -> Result<Json<Value>, Failure> {
    save(&state, None, input).await
}

pub async fn edit(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    Json(input): Json<ProjectInput>,
) -> Result<Json<Value>, Failure> {
    if state.project(id).is_none() {
        return Err(refuse(StatusCode::NOT_FOUND, "no such project"));
    }
    save(&state, Some(id), input).await
}

#[cfg(test)]
mod tests {
    use tokio::time::sleep;

    use super::*;

    #[tokio::test]
    async fn a_scope_is_free_for_another_repository_or_another_area() {
        let db = Connection::open_in_memory().unwrap();
        let state = AppState::new(db, "unused".into(), Duration::ZERO, Duration::ZERO, 24);
        let board = "https://dev.azure.com/acme/farm";
        let api = format!("{board}/_git/api");
        let insert =
            "INSERT INTO projects (name, tracker, tracker_url, clone_path, repo_url, scope)
             VALUES ('Api', 'azure_devops', ?1, '/api', ?2, ?3)";
        let scope = json!({"areaPath": "Farm\\Barn"}).to_string();
        let db = state.db.lock().unwrap();
        db.execute(insert, [board, &api, &scope]).unwrap();
        drop(db);
        for (id, url, area, repo, is_free) in [
            (None, board, "Farm\\Barn", "api", false),
            (None, board, "farm", "API", false),
            (
                None,
                "https://dev.azure.com/Acme/Farm",
                "Farm",
                "api",
                false,
            ),
            (Some(2), board, "Farm\\Barn\\Loft", "api", false),
            (None, board, "Farm\\Barn", "web", true),
            (Some(2), board, "Farm", "web", true),
            (None, board, "Farm\\Shed", "api", true),
            (
                None,
                "https://dev.azure.com/acme/other",
                "Farm",
                "api",
                true,
            ),
            (Some(1), board, "Farm\\Barn", "api", true),
        ] {
            let input = json!({"name": "New", "tracker": "azure_devops", "trackerUrl": url,
                "clonePath": "/new", "areaPath": area});
            let input = serde_json::from_value(input).unwrap();
            let checked = state.check_tracker_is_free(id, &input, &format!("{board}/_git/{repo}"));
            assert_eq!(checked.is_ok(), is_free, "{id:?} {url} {area} {repo}");
        }
    }

    async fn assert_ends_without_its_caller(
        call: impl AsyncFnOnce(&str) -> Result<String, String>,
    ) {
        let folder = tempfile::tempdir().unwrap();
        let mark = folder.path().join("pid");
        let script = format!("echo $$ > '{}'; exec sleep 60", mark.display());
        let pid = async {
            loop {
                let written = std::fs::read_to_string(&mark).unwrap_or_default();
                if let Ok(pid) = written.trim().parse::<u32>() {
                    return pid;
                }
                sleep(Duration::from_millis(10)).await;
            }
        };
        let pid = tokio::select! {
            answer = call(&script) => panic!("{answer:?}"),
            pid = pid => pid,
        };

        let ended = async {
            while !start_time(pid).await.is_empty() {
                sleep(Duration::from_millis(50)).await;
            }
        };
        timeout(Duration::from_secs(10), ended).await.unwrap();
    }

    #[tokio::test]
    async fn a_program_is_ended_at_its_limit_when_its_caller_has_stopped_waiting() {
        let limit = Duration::from_secs(2);
        let call = async |script: &str| run_within(limit, "sh", &["-c", script], "").await;
        assert_ends_without_its_caller(call).await;
    }

    #[tokio::test]
    async fn a_program_that_only_reads_is_ended_as_soon_as_its_caller_stops_waiting() {
        let call = async |script: &str| run_read_only("sh", &["-c", script]).await;
        assert_ends_without_its_caller(call).await;
    }
}
