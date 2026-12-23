//! The Move to menu: tracker writes that the host makes itself, with no run.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::poll::{self, Tracker};
use crate::projects::{AppState, Failure, gh, refuse};
use crate::runs::RELEASE;
use crate::tracker_writes;
use crate::work_items::{READY_FOR_AGENT, READY_FOR_HUMAN, WorkItem};

#[derive(Deserialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    ReadyForAgent,
    ReadyForHuman,
    New,
    Publish,
    Unpublish,
    SendBack,
}

#[derive(Deserialize)]
pub struct Move {
    action: Action,
}

pub async fn make(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    Json(Move { action }): Json<Move>,
) -> Result<Json<Value>, Failure> {
    let url = state
        .tracker_url(project_id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    let tracker = Tracker::of(&url).map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if !tracker_writes::are_on() {
        return Err(refuse(StatusCode::CONFLICT, WRITES_OFF));
    }
    state.reserve_move(project_id, number)?;
    // A task of its own: a closed browser tab must not cut the tracker writes in half.
    let moving = tokio::spawn(async move {
        let result = carry_out(&state, project_id, &url, &tracker, number, action).await;
        state.moving.lock().unwrap().remove(&(project_id, number));
        poll::refresh(&state, project_id);
        result.map(|()| Json(json!({})))
    });
    moving
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))
}

const WRITES_OFF: &str = "Tracker writes are off";

impl AppState {
    /// Keeps runs and other moves off the work item until its entry in `moving` goes.
    fn reserve_move(&self, project_id: i64, number: i64) -> Result<(), Failure> {
        let planting = self.planting.lock().unwrap();
        let mut moving = self.moving.lock().unwrap();
        let key = (project_id, number);
        if planting.contains_key(&key) || self.unfinished_runs(project_id).contains_key(&number) {
            let message = format!("#{number} has an unfinished run");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        if moving.contains_key(&key) {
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
    url: &str,
    tracker: &Tracker,
    number: i64,
    action: Action,
) -> Result<(), Failure> {
    let failed = |e| refuse(StatusCode::BAD_GATEWAY, e);
    let item = tracker.read_issue(number).await.map_err(failed)?;
    poll::replace(state, project_id, url, number, item.clone());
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
    let written = write(tracker, &item, action).await;
    // After a failure too, since some of the writes may be through.
    poll::reread(state, project_id, url, tracker, number).await;
    written.map_err(failed)
}

async fn write(tracker: &Tracker, item: &WorkItem, action: Action) -> Result<(), String> {
    match action {
        Action::ReadyForAgent => set_tag(tracker, item, READY_FOR_AGENT).await,
        Action::ReadyForHuman => set_tag(tracker, item, READY_FOR_HUMAN).await,
        Action::New => {
            let tags = item.ready_tags().join(",");
            done(tracker.edit(item.number, &["--remove-label", &tags]).await)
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
        Action::SendBack => done(tracker.edit(item.number, RELEASE).await),
    }
}

/// Two calls, since `gh` sends an add and a remove apart anyway and either one can fail alone.
async fn set_tag(tracker: &Tracker, item: &WorkItem, tag: &str) -> Result<(), String> {
    let adds = !item.has_label(tag);
    if adds {
        let repo = tracker.repo();
        // Any failed read counts as missing: this create never changes a label that exists.
        if gh(&["api", &format!("repos/{repo}/labels/{tag}")])
            .await
            .is_err()
        {
            done(poll::write(&["label", "create", tag, "--repo", &repo]).await)?;
        }
        done(tracker.edit(item.number, &["--add-label", tag]).await)?;
    }
    let others = item.triage_tags_besides(tag).join(",");
    if others.is_empty() {
        return Ok(());
    }
    let removed = done(
        tracker
            .edit(item.number, &["--remove-label", &others])
            .await,
    );
    if removed.is_err()
        && adds
        && let Err(e) = tracker.edit(item.number, &["--remove-label", tag]).await
    {
        eprintln!("could not take {tag} off #{} again: {e}", item.number);
    }
    removed
}

/// Writes that were switched off half way count as a failure, since a move is nothing but writes.
fn done(written: Result<bool, String>) -> Result<(), String> {
    written?.then_some(()).ok_or_else(|| WRITES_OFF.into())
}
