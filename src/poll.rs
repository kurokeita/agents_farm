use std::sync::Arc;

use serde::Serialize;

use crate::plots::{Plots, settle};
use crate::projects::{AppState, gh, host_and_path};
use crate::work_items::{WorkItem, from_pages, plot_holders};

const ISSUES_QUERY: &str = include_str!("github_issues.graphql");

#[derive(Serialize, Clone, Copy, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Waiting,
    Failed,
    Ok,
}

/// The latest poll of one project. Only its plots are stored. Any status but `Ok` is the stale mark.
#[derive(Serialize, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PollResult {
    #[serde(skip)]
    tracker_url: String,
    status: Status,
    work_items: Option<Vec<WorkItem>>,
    plots: Plots,
}

impl PollResult {
    fn waiting(tracker_url: &str, plots: Plots) -> PollResult {
        PollResult {
            tracker_url: tracker_url.into(),
            status: Status::Waiting,
            work_items: None,
            plots,
        }
    }
}

/// Polls one project until it is gone. The sleep follows the poll, so polls never overlap.
pub fn start(state: &Arc<AppState>, id: i64, tracker_url: &str) {
    let plots = state.plots(id).expect("read plots");
    let poll = PollResult::waiting(tracker_url, plots);
    state.polls.lock().unwrap().insert(id, poll);
    let state = state.clone();
    tokio::spawn(async move {
        while let Some(tracker_url) = state.tracker_url(id) {
            let result = read_issues(&tracker_url).await;
            if let Err(e) = &result {
                eprintln!("poll of project {id} failed: {e}");
            }
            record(&state, id, &tracker_url, result.ok());
            tokio::time::sleep(state.poll_interval).await;
        }
    });
}

pub fn reset(state: &AppState, id: i64, tracker_url: &str) {
    let mut polls = state.polls.lock().unwrap();
    let poll = PollResult::waiting(tracker_url, vec![None]);
    store_plots(state, id, &poll.plots);
    polls.insert(id, poll);
}

fn store_plots(state: &AppState, id: i64, plots: &[Option<i64>]) {
    if let Err(e) = state.save_plots(id, plots) {
        eprintln!("could not store the plots of project {id}: {e}");
    }
}

/// `None` is a failed poll: the last work items stay. A poll of an old Tracker URL is dropped.
fn record(state: &AppState, id: i64, tracker_url: &str, work_items: Option<Vec<WorkItem>>) {
    let mut polls = state.polls.lock().unwrap();
    let Some(poll) = polls.get_mut(&id).filter(|p| p.tracker_url == tracker_url) else {
        return;
    };
    let next = match work_items {
        Some(items) => PollResult {
            tracker_url: tracker_url.into(),
            status: Status::Ok,
            plots: settle(&poll.plots, &plot_holders(&items)),
            work_items: Some(items),
        },
        None => PollResult {
            status: Status::Failed,
            ..poll.clone()
        },
    };
    if *poll != next {
        if poll.plots != next.plots {
            store_plots(state, id, &next.plots);
        }
        *poll = next;
        let _ = state.changes.send(());
    }
}

// shortcut: a full read of every issue each poll (1 GraphQL point per 100 issues), no changed-since; fine for one dev's repos.
async fn read_issues(tracker_url: &str) -> Result<Vec<WorkItem>, String> {
    const UNREADABLE: &str = "unreadable tracker URL";
    let (_, repo) = host_and_path(tracker_url).ok_or(UNREADABLE)?;
    let (owner, name) = repo.split_once('/').ok_or(UNREADABLE)?;
    let out = gh(&[
        "api",
        "graphql",
        "--paginate",
        "--slurp",
        "-f",
        &format!("owner={owner}"),
        "-f",
        &format!("name={name}"),
        "-f",
        &format!("query={ISSUES_QUERY}"),
    ])
    .await?;
    from_pages(&out).map_err(|e| format!("unexpected poll output: {e}"))
}
