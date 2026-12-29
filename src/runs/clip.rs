//! The clip that a final browser check records of its walk.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Path as UrlPath, Request, State};
use axum::http::{StatusCode, header};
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

/// The path of a clip in `folder`. An agent chose `named`, so it can lead anywhere, also through a link.
fn usable(folder: &Path, named: &Path) -> Result<PathBuf, String> {
    let real = |path: &Path| {
        let error = |e| format!("the host cannot find `{}`: {e}", path.display());
        path.canonicalize().map_err(error)
    };
    let folder = real(folder)?;
    let file = real(&folder.join(named))?;
    let Ok(inside) = file.strip_prefix(&folder) else {
        let named = named.display();
        return Err(format!("`{named}` is outside the run's folder"));
    };
    if !file.is_file() || !is_clip(&file) {
        let (named, types) = (named.display(), TYPES.join(", "));
        return Err(format!("`{named}` is not a file of these types: {types}"));
    }
    if file.metadata().is_ok_and(|file| file.len() == 0) {
        return Err(format!("`{}` is empty", named.display()));
    }
    Ok(inside.into())
}

/// `report` is the agent's outcome file and `named` what it holds as the clip.
pub fn named_by_agent(report: &Path, named: Option<Value>) -> Result<PathBuf, String> {
    let folder = report.parent().unwrap_or(report);
    let named = named.as_ref().and_then(Value::as_str);
    usable(folder, Path::new(named.ok_or("the agent named no clip")?))
}

impl AppState {
    fn clip_of(&self, run: i64, agent: i64) -> Option<Result<PathBuf, String>> {
        let named = self.outcome_of(run, agent)?.clip?;
        let folder = AgentFiles::of(self, run, agent).folder;
        Some(usable(&folder, &named).map(|clip| folder.join(clip)))
    }
}

/// Runs as `run` goes on from a stage that got done.
pub(super) fn leave(state: &Arc<AppState>, run: &Run) {
    let outcome = || state.outcome_of(run.id, run.agents[0].id);
    if run.stage == Stage::DraftPr {
        let link = outcome().and_then(|outcome| outcome.pull_request);
        post(state, run, link.unwrap_or_default());
    } else if run.stage == Stage::Push
        && let Some(rework) = &run.rework
    {
        post(state, run, rework.pull_request.clone());
    } else if run.stage == Stage::FinalBrowserCheck
        && let Some(outcome) = outcome()
        && let Some(why) = outcome.clip_failed
    {
        // An agent that could not record the clip says why in its summary.
        let body = format!(
            "The final browser check passed, but the run has no clip: {why}.\n\n{}",
            outcome.summary
        );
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
            Ok(Ok(())) => ("posted", None),
            Ok(Err(e)) => {
                let may_be =
                    "The clip may not be on the pull request. Look there before you add it by hand";
                ("failed", Some(format!("{may_be}: {e}")))
            }
            Err(e) => {
                let body = format!("The clip is not on the pull request: {e}");
                ("failed", Some(body))
            }
        };
        let store = || {
            let mut db = state.db.lock().unwrap();
            let tx = db.transaction()?;
            let end = "UPDATE runs SET clip = ?1 WHERE id = ?2";
            tx.execute(end, params![result, run])?;
            if let Some(body) = notice {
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
pub fn pull_request(link: &str, of_the_repo: &str) -> Result<u64, String> {
    let error = || format!("`{link}` is not a pull request of {of_the_repo}");
    let split = link.split_at_checked(of_the_repo.len());
    match split {
        Some((start, number)) if start.eq_ignore_ascii_case(of_the_repo) => {
            let number = number.trim_end_matches('/').parse();
            number.map_err(|_| error())
        }
        _ => Err(error()),
    }
}

/// The same on GitHub, with the repository under the name that `link` has for it. An outer error is
/// one of `gh`.
pub async fn on_github(repo: Repo, link: &str) -> Result<Result<(Repo, u64), String>, String> {
    let number_in =
        |repo: &Repo| pull_request(link, &format!("https://github.com/{}/pull/", repo.path()));
    if let Ok(number) = number_in(&repo) {
        return Ok(Ok((repo, number)));
    }
    let repo = repo.present().await?;
    Ok(number_in(&repo).map(|number| (repo, number)))
}

/// An inner error is one of the call that posts, which can have gone through all the same.
async fn upload(
    repo_url: &str,
    link: &str,
    run: i64,
    clip: &Path,
) -> Result<Result<(), String>, String> {
    if let Some(repo) = azure::Repo::of(repo_url) {
        let number = pull_request(link, &format!("{}/pullrequest/", repo.url()))?;
        let end = clip.extension().unwrap_or_default().display();
        // Two runs on one pull request can record under the same name.
        let name = format!("run-{run}.{end}");
        return repo.post_clip(number, TEXT, clip, &name).await;
    }
    let repo = Repo::of(repo_url).ok_or("the clone's origin is on no known tracker")?;
    let (repo, number) = on_github(repo, link).await??;
    Ok(repo.post_clip(number, TEXT, clip).await)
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
    Ok(([(header::X_CONTENT_TYPE_OPTIONS, "nosniff")], served).into_response())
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
        std::fs::write(folder.join("empty.webm"), "").unwrap();

        let whole = folder.join("a.webm").display().to_string();
        for named in ["a.webm", &whole, "raw/b.MOV", "raw/../a.webm", "in.webm"] {
            assert!(usable(&folder, Path::new(named)).is_ok(), "{named}");
        }
        let elsewhere = runs.path().join("10/c.mp4").display().to_string();
        let others = ["../10/c.mp4", &elsewhere, "out.mp4", "/etc/hosts"];
        let no_clips = ["", ".", "agent-1.jsonl", "log.mp4", "raw/folder.webm"];
        for named in others
            .iter()
            .chain(&no_clips)
            .chain(&["gone.webm", "empty.webm"])
        {
            assert!(usable(&folder, Path::new(named)).is_err(), "{named}");
        }
    }
}
