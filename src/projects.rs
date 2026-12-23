use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, Params, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::{Notify, broadcast, mpsc};

use crate::branch;
use crate::inbox::{self, Asked};
use crate::plots::Plots;
use crate::poll::{self, PollResult};
use crate::run_settings;
use crate::runs::{self, Halt, Planting};
use crate::tracker_writes;

pub const FARMHAND_LIMIT: i64 = 12;

// Lock order: polls, planting or asked, then db or freed_farmhands.
pub struct AppState {
    pub db: Mutex<Connection>,
    pub data_dir: PathBuf,
    pub changes: broadcast::Sender<()>,
    /// Agent events as JSON. A slow reader misses some: the stream log holds them all.
    pub transcript: broadcast::Sender<String>,
    pub polls: Mutex<BTreeMap<i64, PollResult>>,
    /// Ends a project's wait for its next poll.
    pub repoll: Mutex<BTreeMap<i64, Arc<Notify>>>,
    /// Each run start whose tracker writes are still on their way, by project and work item.
    pub planting: Mutex<BTreeMap<(i64, i64), Planting>>,
    /// The last one got free last. In memory only: after a restart nobody is still walking back.
    pub freed_farmhands: Mutex<Vec<i64>>,
    /// By agent and request id.
    pub asked: Mutex<BTreeMap<(i64, String), Asked>>,
    /// Ends the live agent of a run, by run.
    pub halts: Mutex<BTreeMap<i64, mpsc::UnboundedSender<Halt>>>,
    pub poll_interval: Duration,
    /// How long an agent gets to end after Pause or Stop, before it is killed.
    pub grace: Duration,
}

impl AppState {
    pub fn new(
        db: Connection,
        data_dir: PathBuf,
        poll_interval: Duration,
        grace: Duration,
    ) -> Arc<AppState> {
        db.execute_batch(runs::TABLES).expect("create run tables");
        db.execute_batch(inbox::TABLE).expect("create inbox table");
        db.execute_batch(run_settings::TABLE)
            .expect("create run defaults table");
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
        // And for one from before run settings.
        let _ = db.execute("ALTER TABLE runs ADD COLUMN run_settings TEXT", []);
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS projects (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                tracker TEXT NOT NULL,
                tracker_url TEXT NOT NULL,
                clone_path TEXT NOT NULL,
                repo_url TEXT NOT NULL,
                settings TEXT
            );
            CREATE TABLE IF NOT EXISTS plots (
                project_id INTEGER NOT NULL,
                position INTEGER NOT NULL,
                work_item INTEGER,
                PRIMARY KEY (project_id, position)
            )",
        )
        .expect("create tables");
        db.execute_batch(runs::RUNS_BY_TRACKER)
            .expect("tie runs to their tracker");
        let state = Arc::new(AppState {
            db: Mutex::new(db),
            data_dir,
            changes: broadcast::channel(16).0,
            transcript: broadcast::channel(1024).0,
            polls: Mutex::default(),
            repoll: Mutex::default(),
            planting: Mutex::default(),
            freed_farmhands: Mutex::default(),
            asked: Mutex::default(),
            halts: Mutex::default(),
            poll_interval,
            grace,
        });
        for project in state.list() {
            poll::start(&state, project.id, &project.tracker_url);
        }
        state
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

    pub fn tracker_url(&self, id: i64) -> Option<String> {
        self.project(id).map(|p| p.tracker_url)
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
        let polls: BTreeMap<i64, PollResult> = polls
            .into_iter()
            .map(|(id, poll)| (id, poll.with_runs(self, id)))
            .collect();
        json!({
            "farm": {
                "projects": self.list(),
                "polls": polls,
                "farmhands": {"limit": FARMHAND_LIMIT, "busy": self.busy_farmhands()},
            },
            "inbox": self.inbox(),
            "trackerWrites": tracker_writes::are_on(),
            "runDefaults": self.run_defaults(),
        })
        .to_string()
    }

    pub fn project(&self, id: i64) -> Option<Project> {
        self.list().into_iter().find(|p| p.id == id)
    }

    fn list(&self) -> Vec<Project> {
        self.rows(
            "SELECT id, name, tracker, tracker_url, clone_path, repo_url, settings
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
                })
            },
        )
    }

    /// With no id, SQLite gives the project a new one.
    fn save(&self, id: Option<i64>, input: ProjectInput, repo_url: String) -> Project {
        let ProjectInput {
            name,
            tracker,
            tracker_url,
            clone_path,
            settings,
        } = input;
        let db = self.db.lock().unwrap();
        db.execute(
            "INSERT OR REPLACE INTO projects
                (id, name, tracker, tracker_url, clone_path, repo_url, settings)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                id,
                name,
                tracker,
                tracker_url,
                clone_path,
                repo_url,
                json!(settings).to_string()
            ],
        )
        .unwrap();
        Project {
            id: db.last_insert_rowid(),
            name,
            tracker,
            tracker_url,
            clone_path,
            repo_url,
            settings,
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Variable {
    pub name: String,
    pub value: String,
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
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            quality_gate_commands: vec![],
            branch_name_template: branch::DEFAULT_TEMPLATE.into(),
            environment_variables: vec![],
            instruction_files: vec![],
        }
    }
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
        for file in &mut self.instruction_files {
            *file = file.trim().into();
            let mut parts = Path::new(file.as_str()).components();
            if !parts.all(|part| matches!(part, Component::Normal(_))) {
                return Err(format!(
                    "The instruction file {file:?} must be a path inside the clone, such as docs/style.md"
                ));
            }
        }
        let mut seen = BTreeSet::new();
        self.instruction_files
            .retain(|file| !file.is_empty() && seen.insert(file.clone()));
        Ok(self)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: i64,
    name: String,
    tracker: String,
    pub tracker_url: String,
    pub clone_path: String,
    pub repo_url: String,
    #[serde(flatten)]
    pub settings: Settings,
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
    match run_command("git", &["-C", clone_path, "remote", "get-url", "origin"]).await {
        Ok(url) => Ok(url.trim().to_string()),
        Err(_) => Err(bad_request(format!(
            "{clone_path} is not a git clone with an origin remote"
        ))),
    }
}

pub async fn run_command(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .output()
        .await
        .map_err(|e| format!("could not run {program}: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    match String::from_utf8_lossy(&out.stderr).trim() {
        "" => Err(format!("{program} failed with {}", out.status)),
        error => Err(error.into()),
    }
}

pub async fn gh(args: &[&str]) -> Result<String, String> {
    run_command("gh", args).await
}

/// Two read calls through `gh`: one against the tracker scope, one against the repo.
/// A failure is a warning, never a refusal to save.
async fn auth_check(tracker_repo: &str, origin_repo: &str) -> Option<String> {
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
    match input.tracker.as_str() {
        "github" => {}
        "azure_devops" => return Err(bad_request("Azure DevOps projects cannot be saved yet")),
        other => return Err(bad_request(format!("unknown tracker {other:?}"))),
    }
    input.settings = input.settings.checked().await.map_err(bad_request)?;
    let (tracker_host, tracker_repo) = host_and_path(&input.tracker_url)
        .ok_or_else(|| bad_request("Tracker URL must look like https://github.com/owner/repo"))?;
    if tracker_host != "github.com" {
        return Err(bad_request(
            "A GitHub project's Tracker URL must be on github.com",
        ));
    }
    // One spelling per repo, so an edit that only respells the URL does not count as a new tracker.
    input.tracker_url = format!("https://{tracker_host}/{tracker_repo}");
    let old_tracker_url = id.and_then(|id| state.tracker_url(id));
    // GitHub ignores case in owner and repo names, so the stored spelling stays.
    if let Some(old) = &old_tracker_url
        && old.eq_ignore_ascii_case(&input.tracker_url)
    {
        input.tracker_url = old.clone();
    }
    // Two projects on one tracker could each run an agent on the same work item.
    let reads_it =
        |p: &Project| Some(p.id) != id && p.tracker_url.eq_ignore_ascii_case(&input.tracker_url);
    if let Some(other) = state.list().into_iter().find(reads_it) {
        let message = format!("The project {} already reads this Tracker URL", other.name);
        return Err(refuse(StatusCode::CONFLICT, message));
    }
    let origin = origin_url(&input.clone_path).await?;
    let (origin_host, origin_repo) = host_and_path(&origin).ok_or_else(|| {
        bad_request("the clone's origin remote is not a URL the factory understands")
    })?;
    // Not the remote as written: it can hold a token, and the SQLite file holds no secret.
    let repo_url = format!("https://{origin_host}/{origin_repo}");
    if origin_host != tracker_host {
        return Err(bad_request(format!(
            "the clone's origin is on {origin_host} but the tracker is on {tracker_host}"
        )));
    }

    let warning = auth_check(&tracker_repo, &origin_repo).await;
    let project = state.save(id, input, repo_url);
    match old_tracker_url {
        None => poll::start(state, project.id, &project.tracker_url),
        Some(old) if old != project.tracker_url => {
            poll::reset(state, project.id, &project.tracker_url)
        }
        Some(_) => {}
    }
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
