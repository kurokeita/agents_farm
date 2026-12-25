//! The clip that a final browser check records of its walk.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rusqlite::{Connection, params};
use serde_json::Value;
use tower_http::services::ServeFile;

use super::Run;
use crate::azure;
use crate::inbox::insert_clip_notice;
use crate::poll::Repo;
use crate::projects::{AppState, Failure, refuse};
use crate::stages::Stage;
use crate::tracker_writes;
use crate::transcript::AgentFiles;

const TYPES: [&str; 3] = ["mp4", "webm", "mov"];

/// Runs at the start. Nobody knows how far the post of a factory that ended came, and one clip too few
/// is better than the same one twice.
pub fn give_up_on_cut_off_posts(db: &Connection) -> rusqlite::Result<()> {
    let body = "The factory ended while it posted the clip, so the clip may be missing. Look at the \
        pull request. The factory does not post it again.";
    let sql =
        "UPDATE runs SET clip = 'failed' WHERE clip = 'posting' RETURNING project_id, work_item";
    let mut cut_off = db.prepare(sql)?;
    let cut_off = cut_off.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    for run in cut_off.collect::<Result<Vec<_>, _>>()? {
        insert_clip_notice(db, run.0, run.1, body)?;
    }
    Ok(())
}

/// What the pull request says beside the clip.
const TEXT: &str = "The final browser check of this branch, recorded by the factory.";

fn is_clip(file: &Path) -> bool {
    let end = file.extension().unwrap_or_default();
    TYPES.iter().any(|kind| end.eq_ignore_ascii_case(kind))
}

/// Also those that no outcome names, such as the raw recordings of an attempt that failed.
pub fn clips_in(folder: &Path) -> Vec<PathBuf> {
    let mut clips = vec![];
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            clips.extend(clips_in(&path));
        } else if is_clip(&path) {
            clips.push(path);
        }
    }
    clips
}

/// The whole path of a clip. An agent chose `named`, so it can lead anywhere, also through a link.
fn usable(folder: &Path, named: &Path) -> Result<PathBuf, String> {
    let real = |path: &Path| {
        let error = |e| format!("the host cannot find `{}`: {e}", path.display());
        path.canonicalize().map_err(error)
    };
    let folder = real(folder)?;
    let file = real(&folder.join(named))?;
    if !file.starts_with(&folder) {
        let named = named.display();
        return Err(format!("`{named}` is outside the run's folder"));
    }
    if !file.is_file() || !is_clip(&file) {
        let (named, types) = (named.display(), TYPES.join(", "));
        return Err(format!("`{named}` is not a file of these types: {types}"));
    }
    Ok(file)
}

/// `report` is the agent's outcome file and `named` what it holds as the clip.
pub fn named_by_agent(report: &Path, named: Option<Value>) -> Result<PathBuf, String> {
    let folder = report.parent().unwrap_or(report);
    let named = named.as_ref().and_then(Value::as_str);
    let clip = usable(folder, Path::new(named.ok_or("the agent named no clip")?))?;
    let folder = folder.canonicalize().map_err(|e| e.to_string())?;
    let inside = clip.strip_prefix(folder).map_err(|e| e.to_string())?;
    Ok(inside.into())
}

impl AppState {
    fn clip_of(&self, run: i64, agent: i64) -> Option<Result<PathBuf, String>> {
        let named = self.outcome_of(run, agent)?.clip?;
        Some(usable(&AgentFiles::of(self, run, agent).folder, &named))
    }
}

/// Runs as `run` goes on from a stage that got done.
pub(super) fn leave(state: &Arc<AppState>, run: &Run) {
    let outcome = state.outcome_of(run.id, run.agents[0].id);
    if run.stage == Stage::DraftPr {
        let link = outcome.and_then(|outcome| outcome.pull_request);
        post(state, run, link.unwrap_or_default());
    } else if run.stage == Stage::FinalBrowserCheck
        && let Some(why) = outcome.and_then(|outcome| outcome.clip_failed)
    {
        let body = format!("The final browser check passed, but the run has no clip: {why}.");
        let db = state.db.lock().unwrap();
        if let Err(e) = insert_clip_notice(&db, run.project.id, run.number, &body) {
            eprintln!("could not store why run {} has no clip: {e}", run.id);
        }
    }
}

/// The run does not wait for the upload, which can take minutes.
fn post(state: &Arc<AppState>, run: &Run, link: String) {
    let last = state.latest_agents(run.id, Stage::FinalBrowserCheck).pop();
    let clip = last.and_then(|agent| state.clip_of(run.id, agent.id));
    let Some(clip) = clip else {
        return;
    };
    if !tracker_writes::allow(&format!("the post of the clip of run {}", run.id)) {
        return;
    }
    // Stored before the upload, since a factory that dies in the middle must not post it again.
    let begin = "UPDATE runs SET clip = 'posting' WHERE id = ?1 AND clip IS NULL";
    let begun = state.db.lock().unwrap().execute(begin, [run.id]);
    match begun {
        Ok(0) => return,
        Ok(_) => {}
        Err(e) => return eprintln!("could not begin to post the clip of run {}: {e}", run.id),
    }
    let (state, repo_url) = (state.clone(), run.project.repo_url.clone());
    let (run, project, number) = (run.id, run.project.id, run.number);
    tokio::spawn(async move {
        let posted = async { upload(&repo_url, &link, run, &clip?).await }.await;
        let (result, notice) = match posted {
            Ok(()) => ("posted", None),
            Err(e) => ("failed", Some(e)),
        };
        let store = || {
            let mut db = state.db.lock().unwrap();
            let tx = db.transaction()?;
            let end = "UPDATE runs SET clip = ?1 WHERE id = ?2";
            tx.execute(end, params![result, run])?;
            if let Some(e) = notice {
                let body = format!("The clip is not on the pull request: {e}");
                insert_clip_notice(&tx, project, number, &body)?;
            }
            tx.commit()
        };
        if let Err(e) = store() {
            eprintln!("could not store that the clip of run {run} is {result}: {e}");
        }
        let _ = state.changes.send(());
    });
}

/// `link` comes from an agent, so only a pull request of the run's own repository counts.
fn pull_request(link: &str, of_the_repo: &str) -> Result<u64, String> {
    let split = link.split_at_checked(of_the_repo.len());
    let (start, number) = split.unwrap_or_default();
    let number = number.trim_end_matches('/').parse().ok();
    number
        .filter(|_| start.eq_ignore_ascii_case(of_the_repo))
        .ok_or_else(|| format!("`{link}` is not a pull request of {of_the_repo}"))
}

async fn upload(repo_url: &str, link: &str, run: i64, clip: &Path) -> Result<(), String> {
    if let Some(repo) = azure::Repo::of(repo_url) {
        let number = pull_request(link, &format!("{}/pullrequest/", repo.url()))?;
        let end = clip.extension().unwrap_or_default().display();
        // Two runs on one pull request can record under the same name.
        let name = format!("run-{run}.{end}");
        return repo.post_clip(number, TEXT, clip, &name).await;
    }
    let repo = Repo::of(repo_url).ok_or("the clone's origin is on no known tracker")?;
    let pages = format!("https://github.com/{}/pull/", repo.path());
    repo.post_clip(pull_request(link, &pages)?, TEXT, clip)
        .await
}

/// Answers a request for a part of the file too, which a player needs to jump.
pub async fn play(
    State(state): State<Arc<AppState>>,
    UrlPath(agent): UrlPath<i64>,
    request: Request,
) -> Result<Response, Failure> {
    let clip = state
        .run_of(agent)
        .and_then(|(run, _)| state.clip_of(run, agent)?.ok())
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "this agent has no clip"))?;
    let served = ServeFile::new(clip).try_call(request).await;
    let served = served.map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut served = served.into_response();
    let nosniff = HeaderValue::from_static("nosniff");
    let headers = served.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, nosniff);
    Ok(served)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_video_in_the_runs_own_folder_is_usable() {
        let runs = tempfile::tempdir().unwrap();
        let folder = runs.path().join("1");
        std::fs::create_dir_all(folder.join("raw/folder.webm")).unwrap();
        std::fs::create_dir(runs.path().join("10")).unwrap();
        let clips = ["1/a.webm", "1/raw/b.MOV", "1/agent-1.jsonl", "10/c.mp4"];
        for file in clips {
            std::fs::write(runs.path().join(file), "clip").unwrap();
        }
        let link = |to: &str, name: &str| {
            std::os::unix::fs::symlink(runs.path().join(to), folder.join(name)).unwrap();
        };
        link("10/c.mp4", "out.mp4");
        link("1/agent-1.jsonl", "log.mp4");
        link("1/a.webm", "in.webm");

        let whole = folder.join("a.webm").display().to_string();
        for named in ["a.webm", &whole, "raw/b.MOV", "raw/../a.webm", "in.webm"] {
            assert!(usable(&folder, Path::new(named)).is_ok(), "{named}");
        }
        let elsewhere = runs.path().join("10/c.mp4").display().to_string();
        let others = ["../10/c.mp4", &elsewhere, "out.mp4", "/etc/hosts"];
        let no_clips = ["", ".", "agent-1.jsonl", "log.mp4", "raw/folder.webm"];
        for named in others.iter().chain(&no_clips).chain(&["gone.webm"]) {
            assert!(usable(&folder, Path::new(named)).is_err(), "{named}");
        }
    }
}
