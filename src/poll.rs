use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::plots::{Plots, settle};
use crate::projects::{AppState, Failure, gh, host_and_path, refuse};
use crate::runs::ListedRun;
use crate::tracker_writes;
use crate::work_items::{WorkItem, from_issue, from_pages, plot_holders};

const ISSUES_QUERY: &str = include_str!("github_issues.graphql");

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Waiting,
    Failed,
    Ok,
}

/// The latest poll of one project. Only its plots are stored. Any status but `Ok` is the stale mark.
/// The work items hold tracker facts alone: `with_runs` puts the factory's runs on top.
#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PollResult {
    #[serde(skip)]
    tracker_url: String,
    /// Counts `replace` calls, so a poll that began before one is dropped as outdated.
    #[serde(skip)]
    replaced: u64,
    status: Status,
    work_items: Option<Vec<WorkItem>>,
    plots: Plots,
    /// By work item number. Empty until `with_runs`.
    runs: BTreeMap<i64, Vec<ListedRun>>,
}

impl PollResult {
    pub fn has_plot(&self, number: i64) -> bool {
        self.plots.contains(&Some(number))
    }

    fn waiting(tracker_url: &str, plots: Plots) -> PollResult {
        PollResult {
            tracker_url: tracker_url.into(),
            replaced: 0,
            status: Status::Waiting,
            work_items: None,
            plots,
            runs: BTreeMap::new(),
        }
    }

    /// With the moves on their way too. The plots leave those out: a move that fails has to find its
    /// work item in its old place.
    pub fn with_runs(mut self, state: &AppState, id: i64) -> PollResult {
        self.work_items = self.work_items.map(|items| {
            let items = with_runs(state, id, items);
            let moving = state.moving.lock().unwrap();
            let shown = |item: WorkItem| match moving.get(&(id, item.number)) {
                Some(target) => item.moving_to(*target),
                None => item,
            };
            items.into_iter().map(shown).collect()
        });
        self.runs = state.listed_runs(id);
        self
    }
}

fn with_runs(state: &AppState, id: i64, items: Vec<WorkItem>) -> Vec<WorkItem> {
    let planting = state.planting.lock().unwrap();
    let runs = state.unfinished_runs(id);
    items
        .into_iter()
        .map(|item| {
            let pending = planting.get(&(id, item.number)).map(|p| p.state);
            let active = runs.get(&item.number).copied();
            item.with_run(pending, active)
        })
        .collect()
}

/// Polls one project until it is gone. The sleep follows the poll, so polls never overlap.
pub fn start(state: &Arc<AppState>, id: i64, tracker_url: &str) {
    let poll = PollResult::waiting(tracker_url, state.plots(id));
    state.polls.lock().unwrap().insert(id, poll);
    let repoll = Arc::new(Notify::new());
    state.repoll.lock().unwrap().insert(id, repoll.clone());
    let state = state.clone();
    tokio::spawn(async move {
        while let Some(tracker_url) = state.tracker_url(id) {
            let replaced = replaced(&state, id);
            let result = read_issues(&tracker_url).await;
            if let Err(e) = &result {
                eprintln!("poll of project {id} failed: {e}");
            }
            if record(&state, id, &tracker_url, replaced, result) {
                tokio::select! {
                    () = tokio::time::sleep(state.poll_interval) => {}
                    () = repoll.notified() => {}
                }
            }
        }
    });
}

/// For a new Tracker URL: the plots go, and the next poll starts at once.
pub fn reset(state: &AppState, id: i64, tracker_url: &str) {
    let mut polls = state.polls.lock().unwrap();
    let poll = PollResult::waiting(tracker_url, vec![None]);
    store_plots(state, id, &poll.plots);
    polls.insert(id, poll);
    poll_now(state, id);
}

fn poll_now(state: &AppState, id: i64) {
    if let Some(repoll) = state.repoll.lock().unwrap().get(&id) {
        repoll.notify_one();
    }
}

fn store_plots(state: &AppState, id: i64, plots: &[Option<i64>]) {
    if let Err(e) = state.save_plots(id, plots) {
        eprintln!("could not store the plots of project {id}: {e}");
    }
}

fn settle_plots(state: &AppState, id: i64, poll: &mut PollResult) {
    let Some(items) = poll.work_items.clone() else {
        return;
    };
    let plots = settle(&poll.plots, &plot_holders(&with_runs(state, id, items)));
    if plots != poll.plots {
        store_plots(state, id, &plots);
        poll.plots = plots;
    }
}

/// After a failed poll the last work items stay. A poll of an old Tracker URL is dropped.
/// `false` when a `replace` outdated the poll, so the project needs a new read at once.
fn record(
    state: &AppState,
    id: i64,
    tracker_url: &str,
    replaced: Option<u64>,
    work_items: Result<Vec<WorkItem>, String>,
) -> bool {
    let mut polls = state.polls.lock().unwrap();
    let Some(poll) = polls.get_mut(&id).filter(|p| p.tracker_url == tracker_url) else {
        return true;
    };
    if Some(poll.replaced) != replaced {
        return false;
    }
    if let Err(e) = state.report_poll(id, work_items.as_ref().err().map(String::as_str)) {
        eprintln!("could not store the poll notice of project {id}: {e}");
    }
    let mut next = poll.clone();
    match work_items {
        Ok(items) => {
            next.status = Status::Ok;
            next.work_items = Some(items);
            settle_plots(state, id, &mut next);
        }
        Err(_) => next.status = Status::Failed,
    }
    if *poll != next {
        *poll = next;
        let _ = state.changes.send(());
    }
    true
}

fn replaced(state: &AppState, id: i64) -> Option<u64> {
    state.polls.lock().unwrap().get(&id).map(|p| p.replaced)
}

/// Derives again after a run changed, with the tracker facts at hand.
pub fn refresh(state: &AppState, id: i64) {
    if let Some(poll) = state.polls.lock().unwrap().get_mut(&id) {
        settle_plots(state, id, poll);
    }
    let _ = state.changes.send(());
}

/// Swaps in fresh facts of one work item. `None` is Hidden. The caller refreshes.
pub fn replace(state: &AppState, id: i64, tracker_url: &str, number: i64, item: Option<WorkItem>) {
    let mut polls = state.polls.lock().unwrap();
    let Some(poll) = polls.get_mut(&id).filter(|p| p.tracker_url == tracker_url) else {
        return;
    };
    poll.replaced += 1;
    let Some(items) = poll.work_items.as_mut() else {
        return;
    };
    let place = items.iter().position(|w| w.number == number);
    match (place, item) {
        (Some(place), Some(item)) => items[place] = item,
        (Some(place), None) => {
            items.remove(place);
        }
        (None, Some(item)) => items.push(item),
        (None, None) => {}
    }
}

/// Brings in what was written to one work item, ahead of the next poll. The caller refreshes.
pub async fn reread(state: &AppState, id: i64, tracker_url: &str, tracker: &Tracker, number: i64) {
    match tracker.read_issue(number).await {
        Ok(item) => replace(state, id, tracker_url, number, item),
        Err(e) => {
            eprintln!("could not read #{number} of project {id} again: {e}");
            poll_now(state, id);
        }
    }
}

/// Refresh in the detail pane: one read of one work item, outside the project's timer.
pub async fn refresh_one(
    State(state): State<Arc<AppState>>,
    UrlPath((id, number)): UrlPath<(i64, i64)>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let url = state
        .tracker_url(id)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such project"))?;
    let failed = |e| refuse(StatusCode::BAD_GATEWAY, e);
    let tracker = Tracker::of(&url).map_err(failed)?;
    // A run that ended during the read brought newer facts, so read again.
    let item = loop {
        let before = replaced(&state, id);
        let item = tracker.read_issue(number).await.map_err(failed)?;
        if replaced(&state, id) == before {
            break item;
        }
    };
    replace(&state, id, &url, number, item);
    refresh(&state, id);
    Ok(Json(json!({})))
}

pub struct Tracker {
    owner: String,
    name: String,
}

impl Tracker {
    pub fn of(tracker_url: &str) -> Result<Tracker, String> {
        host_and_path(tracker_url)
            .and_then(|(_, repo)| {
                let (owner, name) = repo.split_once('/')?;
                Some(Tracker {
                    owner: owner.into(),
                    name: name.into(),
                })
            })
            .ok_or_else(|| "unreadable tracker URL".into())
    }

    pub fn repo(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }

    async fn query(&self, operation: &str, options: &[&str]) -> Result<String, String> {
        let owner = format!("owner={}", self.owner);
        let name = format!("name={}", self.name);
        let operation = format!("operationName={operation}");
        let query = format!("query={ISSUES_QUERY}");
        let mut args = vec!["api", "graphql"];
        args.extend(options);
        args.extend(["-f", &owner, "-f", &name, "-f", &operation, "-f", &query]);
        gh(&args).await
    }

    /// `None` is Hidden.
    pub async fn read_issue(&self, number: i64) -> Result<Option<WorkItem>, String> {
        let number = format!("number={number}");
        let out = self.query("OneIssue", &["-F", &number]).await?;
        from_issue(&out).map_err(|e| format!("unexpected issue output: {e}"))
    }

    /// See `write`.
    pub async fn edit(&self, number: i64, change: &[&str]) -> Result<bool, String> {
        let (number, repo) = (number.to_string(), self.repo());
        let mut args = vec!["issue", "edit", &number, "--repo", &repo];
        args.extend(change);
        write(&args).await
    }
}

/// `false` when tracker writes are off, so nothing was written.
pub async fn write(args: &[&str]) -> Result<bool, String> {
    if !tracker_writes::are_on() {
        eprintln!("tracker writes are off, skipped: gh {}", args.join(" "));
        return Ok(false);
    }
    let written = gh(args).await.map(|_| true);
    // GitHub asks for at least one second between mutating requests.
    tokio::time::sleep(Duration::from_secs(1)).await;
    written
}

// shortcut: a full read of every issue each poll (1 GraphQL point per 100 issues), no changed-since; fine for one dev's repos.
async fn read_issues(tracker_url: &str) -> Result<Vec<WorkItem>, String> {
    let out = Tracker::of(tracker_url)?
        .query("Issues", &["--paginate", "--slurp"])
        .await?;
    from_pages(&out).map_err(|e| format!("unexpected poll output: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poll_that_began_before_a_replace_is_dropped() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let state = AppState::new(db, "unused".into(), Duration::ZERO, Duration::ZERO);
        let poll = PollResult::waiting("url", vec![None]);
        state.polls.lock().unwrap().insert(1, poll);
        let status = || state.polls.lock().unwrap()[&1].status;

        replace(&state, 1, "url", 41, None);
        assert!(!record(&state, 1, "url", Some(0), Ok(vec![])));
        assert!(status() == Status::Waiting);

        assert!(record(&state, 1, "url", Some(1), Ok(vec![])));
        assert!(status() == Status::Ok);
    }
}
