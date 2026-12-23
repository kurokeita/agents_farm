use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::broadcast;

use crate::inbox::{self, Asked};
use crate::plots::Plots;
use crate::poll::{self, PollResult};
use crate::runs;

pub const FARMHAND_LIMIT: i64 = 12;

// Lock order: polls, planting or asked, then db or freed_farmhands.
pub struct AppState {
    pub db: Mutex<Connection>,
    pub data_dir: PathBuf,
    pub changes: broadcast::Sender<()>,
    /// Agent events as JSON. A slow reader misses some: the stream log holds them all.
    pub transcript: broadcast::Sender<String>,
    pub polls: Mutex<BTreeMap<i64, PollResult>>,
    /// The farmhand of each Plant whose tracker writes are still on their way, by project and
    /// work item.
    pub planting: Mutex<BTreeMap<(i64, i64), i64>>,
    /// The last one got free last. In memory only: after a restart nobody is still walking back.
    pub freed_farmhands: Mutex<Vec<i64>>,
    /// By agent and request id.
    pub asked: Mutex<BTreeMap<(i64, String), Asked>>,
    pub poll_interval: Duration,
}

impl AppState {
    pub fn new(db: Connection, data_dir: PathBuf, poll_interval: Duration) -> Arc<AppState> {
        db.execute_batch(runs::TABLES).expect("create run tables");
        db.execute_batch(inbox::TABLE).expect("create inbox table");
        // For a file from before agents had farmhands. On any other file the column is there.
        let _ = db.execute("ALTER TABLE agents ADD COLUMN farmhand INTEGER", []);
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS projects (
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                tracker TEXT NOT NULL,
                tracker_url TEXT NOT NULL,
                clone_path TEXT NOT NULL,
                repo_url TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS plots (
                project_id INTEGER NOT NULL,
                position INTEGER NOT NULL,
                work_item INTEGER,
                PRIMARY KEY (project_id, position)
            )",
        )
        .expect("create tables");
        let state = Arc::new(AppState {
            db: Mutex::new(db),
            data_dir,
            changes: broadcast::channel(16).0,
            transcript: broadcast::channel(1024).0,
            polls: Mutex::default(),
            planting: Mutex::default(),
            freed_farmhands: Mutex::default(),
            asked: Mutex::default(),
            poll_interval,
        });
        for project in state.list() {
            poll::start(&state, project.id, &project.tracker_url);
        }
        state
    }

    pub fn tracker_url(&self, id: i64) -> Option<String> {
        let db = self.db.lock().unwrap();
        db.query_row(
            "SELECT tracker_url FROM projects WHERE id = ?1",
            [id],
            |r| r.get(0),
        )
        .ok()
    }

    pub fn plots(&self, project_id: i64) -> rusqlite::Result<Plots> {
        let db = self.db.lock().unwrap();
        let mut stmt =
            db.prepare("SELECT work_item FROM plots WHERE project_id = ?1 ORDER BY position")?;
        let plots: Plots = stmt
            .query_map([project_id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(if plots.is_empty() { vec![None] } else { plots })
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

    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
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
        })
        .to_string()
    }

    pub fn project(&self, id: i64) -> Option<Project> {
        self.list().into_iter().find(|p| p.id == id)
    }

    fn list(&self) -> Vec<Project> {
        let db = self.db.lock().unwrap();
        let mut stmt = db
            .prepare("SELECT id, name, tracker, tracker_url, clone_path, repo_url FROM projects ORDER BY id")
            .unwrap();
        stmt.query_map([], |r| {
            Ok(Project {
                id: r.get(0)?,
                name: r.get(1)?,
                tracker: r.get(2)?,
                tracker_url: r.get(3)?,
                clone_path: r.get(4)?,
                repo_url: r.get(5)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    fn exists(&self, id: i64) -> bool {
        let db = self.db.lock().unwrap();
        db.query_row("SELECT 1 FROM projects WHERE id = ?1", [id], |_| Ok(()))
            .is_ok()
    }

    fn save(&self, id: Option<i64>, input: &ProjectInput, repo_url: &str) -> Project {
        let db = self.db.lock().unwrap();
        let mut project = Project {
            id: id.unwrap_or_default(),
            name: input.name.trim().into(),
            tracker: input.tracker.clone(),
            tracker_url: input.tracker_url.trim().into(),
            clone_path: input.clone_path.trim().into(),
            repo_url: repo_url.into(),
        };
        let Project {
            name,
            tracker,
            tracker_url,
            clone_path,
            repo_url,
            ..
        } = &project;
        if id.is_some() {
            db.execute(
                "UPDATE projects SET name = ?1, tracker = ?2, tracker_url = ?3, clone_path = ?4, repo_url = ?5 WHERE id = ?6",
                params![name, tracker, tracker_url, clone_path, repo_url, project.id],
            )
            .unwrap();
        } else {
            db.execute(
                "INSERT INTO projects (name, tracker, tracker_url, clone_path, repo_url) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![name, tracker, tracker_url, clone_path, repo_url],
            )
            .unwrap();
            project.id = db.last_insert_rowid();
        }
        project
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
    repo_url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectInput {
    name: String,
    tracker: String,
    tracker_url: String,
    clone_path: String,
}

pub type Failure = (StatusCode, Json<Value>);

pub fn refuse(status: StatusCode, message: impl Into<String>) -> Failure {
    (status, Json(json!({"error": message.into()})))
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
    let path = path.trim_end_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let mut parts = path.split('/');
    let (owner, repo) = (parts.next()?, parts.next()?);
    (!host.is_empty() && !owner.is_empty() && !repo.is_empty() && parts.next().is_none())
        .then(|| (host, format!("{owner}/{repo}")))
}

async fn origin_url(clone_path: &str) -> Result<String, Failure> {
    let out = Command::new("git")
        .args(["-C", clone_path, "remote", "get-url", "origin"])
        .output()
        .await;
    match out {
        Ok(out) if out.status.success() => {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        }
        _ => Err(refuse(
            StatusCode::BAD_REQUEST,
            format!("{clone_path} is not a git clone with an origin remote"),
        )),
    }
}

pub async fn gh(args: &[&str]) -> Result<String, String> {
    let out = Command::new("gh")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("could not run gh: {e}"))?;
    if out.status.success() {
        return Ok(String::from_utf8_lossy(&out.stdout).into_owned());
    }
    Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
}

/// Two read calls through `gh`: one against the tracker scope, one against the repo.
/// A failure is a warning, never a refusal to save.
async fn auth_check(tracker_repo: &str, origin_repo: &str) -> Option<String> {
    let tracker = gh(&[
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
    ])
    .await
    .err()
    .map(|e| format!("Auth check failed for the tracker {tracker_repo}: {e}"));
    let repo = gh(&["repo", "view", origin_repo, "--json", "nameWithOwner"])
        .await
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
    if input.name.trim().is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "Name is required"));
    }
    match input.tracker.as_str() {
        "github" => {}
        "azure_devops" => {
            return Err(refuse(
                StatusCode::BAD_REQUEST,
                "Azure DevOps projects cannot be saved yet",
            ));
        }
        other => {
            return Err(refuse(
                StatusCode::BAD_REQUEST,
                format!("unknown tracker {other:?}"),
            ));
        }
    }
    let (tracker_host, tracker_repo) = host_and_path(&input.tracker_url).ok_or_else(|| {
        refuse(
            StatusCode::BAD_REQUEST,
            "Tracker URL must look like https://github.com/owner/repo",
        )
    })?;
    if tracker_host != "github.com" {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            "A GitHub project's Tracker URL must be on github.com",
        ));
    }
    // One spelling per repo, so an edit that only respells the URL does not count as a new tracker.
    input.tracker_url = format!("https://{tracker_host}/{tracker_repo}");
    let repo_url = origin_url(input.clone_path.trim()).await?;
    let (origin_host, origin_repo) = host_and_path(&repo_url).ok_or_else(|| {
        refuse(
            StatusCode::BAD_REQUEST,
            format!("the origin remote {repo_url} is not a URL the factory understands"),
        )
    })?;
    if origin_host != tracker_host {
        return Err(refuse(
            StatusCode::BAD_REQUEST,
            format!("the clone's origin is on {origin_host} but the tracker is on {tracker_host}"),
        ));
    }

    let warning = auth_check(&tracker_repo, &origin_repo).await;
    let old_tracker_url = id.and_then(|id| state.tracker_url(id));
    let project = state.save(id, &input, &repo_url);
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
    if !state.exists(id) {
        return Err(refuse(StatusCode::NOT_FOUND, "no such project"));
    }
    save(&state, Some(id), input).await
}
