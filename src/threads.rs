//! The Threads tab: the comments of a work item and the threads of its pull requests, read from the
//! tracker when the dev asks for them and never with a poll.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::Serialize;

use crate::azure;
use crate::poll::{self, Repo};
use crate::projects::{AppState, Failure, refuse};
use crate::work_items::{Discussion, ItemComment};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Threads {
    comments: Part<ItemComment>,
    pull_requests: Vec<PullRequest>,
}

#[derive(Serialize)]
struct PullRequest {
    url: String,
    #[serde(flatten)]
    threads: Part<Discussion>,
}

/// Each part fails alone, so one that does hides no other.
#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Part<T> {
    Read(Vec<T>),
    Error(String),
}

impl<T> From<Result<Vec<T>, String>> for Part<T> {
    fn from(read: Result<Vec<T>, String>) -> Part<T> {
        read.map_or_else(Part::Error, Part::Read)
    }
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    Path((project_id, number)): Path<(i64, i64)>,
) -> Result<Json<Threads>, Failure> {
    let item = poll::last_read(&state, project_id, number);
    let (Some(tracker), Some(item)) = (state.tracker(project_id), item) else {
        let message = format!("#{number} is not on the board");
        return Err(refuse(StatusCode::NOT_FOUND, message));
    };
    let (comments, pull_requests) = tokio::join!(
        tracker.comments(number),
        of_pull_requests(item.pull_requests)
    );
    Ok(Json(Threads {
        comments: comments.into(),
        pull_requests,
    }))
}

// shortcut: one after the other, up to two seconds each on Azure DevOps; read them side by side once
// work items with many pull requests load too slowly.
async fn of_pull_requests(links: Vec<String>) -> Vec<PullRequest> {
    let mut read = vec![];
    for url in links {
        let threads = of_pull_request(&url).await.into();
        read.push(PullRequest { url, threads });
    }
    read
}

async fn of_pull_request(link: &str) -> Result<Vec<Discussion>, String> {
    if let Some((repo, number)) = link.rsplit_once("/pullrequest/")
        && let (Some(repo), Ok(number)) = (azure::Repo::of(repo), number.parse())
    {
        return repo.discussions(number).await;
    }
    if let Some((repo, number)) = link.rsplit_once("/pull/")
        && let Some(repo) = Repo::of(repo)
    {
        return Ok(repo.review_threads(number).await?.1);
    }
    Err(format!("`{link}` is no link of a pull request"))
}
