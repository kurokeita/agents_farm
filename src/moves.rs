//! The Move to menu: tracker writes that the host makes itself, with no run.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::poll::{self, RELEASE, Repo, Tracker};
use crate::projects::{AppState, Failure, gh, refuse};
use crate::tracker_writes;
use crate::work_items::{Action, READY_FOR_AGENT, READY_FOR_HUMAN, WorkItem};

#[derive(Deserialize)]
pub struct Move {
    action: Action,
}

pub async fn make(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    Json(Move { action }): Json<Move>,
) -> Result<Json<Value>, Failure> {
    let tracker = state
        .tracker(project_id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    if !tracker_writes::are_on() {
        return Err(refuse(StatusCode::CONFLICT, tracker_writes::ARE_OFF));
    }
    state.reserve_move(project_id, number)?;
    // A task of its own: a closed browser tab must not cut the tracker writes in half.
    let moving = tokio::spawn(async move {
        poll::refresh(&state, project_id);
        let result = carry_out(&state, project_id, &tracker, number, action).await;
        state.moving.lock().unwrap().remove(&(project_id, number));
        poll::refresh(&state, project_id);
        result.map(|()| Json(json!({})))
    });
    moving
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))
}

impl AppState {
    /// Keeps runs and other moves off the work item until its entry in `moving` goes.
    fn reserve_move(&self, project_id: i64, number: i64) -> Result<(), Failure> {
        let polls = self.polls.lock().unwrap();
        let planting = self.planting.lock().unwrap();
        let holds = self.holds(&polls);
        let mut moving = self.moving.lock().unwrap();
        self.check_not_removing(project_id)?;
        let key = (project_id, number);
        if planting.contains_key(&key) || self.unfinished_runs(project_id).contains_key(&number) {
            let message = format!("#{number} has an unfinished run");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        holds.check(project_id, number)?;
        poll::check_guess(&polls, &holds, key)?;
        let is_same = |(p, n): &(i64, i64)| *n == number && holds.share_a_tracker(project_id, *p);
        if moving.keys().any(is_same) {
            let message = format!("#{number} is being moved already");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        moving.insert(key, None);
        Ok(())
    }
}

async fn carry_out(
    state: &AppState,
    project_id: i64,
    tracker: &Tracker,
    number: i64,
    action: Action,
) -> Result<(), Failure> {
    let failed = |e| refuse(StatusCode::BAD_GATEWAY, e);
    let kept = poll::kept(state, project_id);
    let mut item = tracker.read_one(number, &kept).await.map_err(failed)?;
    if let Some(item) = item.as_mut().filter(|item| item.is_out_for_review()) {
        // No move needs them, so a failed read of them must not stop one.
        let before = poll::last_read(state, project_id, number);
        item.threads = before.and_then(|before| before.threads);
    }
    poll::replace(state, project_id, tracker, number, &kept, item.clone());
    // Again, since the read can bring the first pull request of another project.
    let holds = state.holds(&state.polls.lock().unwrap());
    holds.check(project_id, number)?;
    let had_worktree = holds.has_worktree(project_id, number);
    let own = |item: &WorkItem| state.own_unless_held(project_id, had_worktree, item);
    let item = item.as_ref().map(own).transpose()?;
    let (item, target) = item
        .and_then(|item| {
            let target = item.target_of(action)?;
            Some((item, target))
        })
        .ok_or_else(|| {
            let message = format!("This move does not apply to #{number} in its present state");
            refuse(StatusCode::CONFLICT, message)
        })?;
    let key = (project_id, number);
    state.moving.lock().unwrap().insert(key, Some(target));
    poll::refresh(state, project_id);
    let written = match tracker {
        Tracker::GitHub(repo) => write(repo, &item, action).await,
        Tracker::AzureDevOps(board) => {
            done(board.make_move(&item, action, |item| own(item).ok()).await)
        }
    };
    // After a failure too, since some of the writes may be through.
    poll::reread(state, project_id, tracker, number).await;
    written.map_err(failed)
}

async fn write(repo: &Repo, item: &WorkItem, action: Action) -> Result<(), String> {
    match action {
        Action::ReadyForAgent => set_tag(repo, item, READY_FOR_AGENT).await,
        Action::ReadyForHuman => set_tag(repo, item, READY_FOR_HUMAN).await,
        Action::New => {
            let tags = item.ready_tags().join(",");
            done(repo.edit(item.number, &["--remove-label", &tags]).await)
        }
        Action::Publish => {
            for url in item.open_pull_requests(true) {
                done(poll::write(&["pr", "ready", url]).await)?;
            }
            Ok(())
        }
        Action::Unpublish => {
            for url in item.open_pull_requests(false) {
                done(poll::write(&["pr", "ready", url, "--undo"]).await)?;
            }
            Ok(())
        }
        // A work item that this applies to has no ready tag: with one it would not be in progress.
        Action::SendBack => done(repo.edit(item.number, RELEASE).await),
    }
}

/// Two calls, since `gh` sends an add and a remove apart anyway and either one can fail alone.
async fn set_tag(repo: &Repo, item: &WorkItem, tag: &str) -> Result<(), String> {
    let adds = !item.has_label(tag);
    if adds {
        let path = repo.path();
        // Any failed read counts as missing: this create never changes a label that exists.
        if gh(&["api", &format!("repos/{path}/labels/{tag}")])
            .await
            .is_err()
        {
            done(poll::write(&["label", "create", tag, "--repo", &path]).await)?;
        }
        done(repo.edit(item.number, &["--add-label", tag]).await)?;
    }
    let others = item.triage_tags_besides(tag).join(",");
    if others.is_empty() {
        return Ok(());
    }
    let removed = done(repo.edit(item.number, &["--remove-label", &others]).await);
    if removed.is_err()
        && adds
        && let Err(e) = repo.edit(item.number, &["--remove-label", tag]).await
    {
        eprintln!("could not take {tag} off #{} again: {e}", item.number);
    }
    removed
}

/// Writes that were switched off half way count as a failure, since a move is nothing but writes.
fn done(written: Result<bool, String>) -> Result<(), String> {
    let off = || tracker_writes::ARE_OFF.into();
    written?.then_some(()).ok_or_else(off)
}
