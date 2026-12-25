//! What the runs of a work item left to fix, which the Fix dialog lists.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::OF_ITS_TRACKER;
use crate::poll;
use crate::projects::{AppState, Failure, refuse};
use crate::review::{Finding, Judgment};
use crate::stream::{RowEnd, Status};
use crate::work_items::Thread;

/// What a rework run was started with, as its run stores it.
#[derive(Deserialize)]
struct Rework {
    rows: Vec<Picked>,
}

#[derive(Deserialize)]
struct Picked {
    #[serde(flatten)]
    row: Row,
}

#[derive(Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
enum Row {
    /// `number` is its place in the Judge's list of `run`, from 1.
    Finding {
        run: i64,
        number: usize,
    },
    Thread {
        id: String,
    },
}

#[derive(Serialize)]
struct ParkedFinding {
    run: i64,
    number: usize,
    /// Its reason is why the run did not fix it.
    #[serde(flatten)]
    finding: Finding,
}

#[derive(Serialize)]
struct ListedThread {
    #[serde(flatten)]
    thread: Thread,
    /// A rework run has fixed it and pushed that, but nobody has resolved it.
    addressed: bool,
}

impl AppState {
    /// The link of the pull request that the work item's runs opened last, as the agent gave it, and
    /// the repository of that run.
    pub fn opened_pull_request(&self, project_id: i64, number: i64) -> Option<(String, String)> {
        let openers = format!(
            "SELECT r.id, a.id, COALESCE(r.repo_url, (SELECT repo_url FROM projects WHERE id = ?1))
             FROM runs r JOIN agents a ON a.run_id = r.id
             WHERE r.project_id = ?1 AND r.work_item = ?2 AND a.stage = 'draft-pr'
                AND r.{OF_ITS_TRACKER} ORDER BY a.id DESC"
        );
        let openers = self.rows(&openers, [project_id, number], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        });
        openers.into_iter().find_map(|(run, agent, repo_url)| {
            Some((self.outcome_of(run, agent)?.pull_request?, repo_url))
        })
    }

    /// The rows that the rework runs of a work item fixed. A thread counts once its fix is pushed.
    fn fixed_rows(&self, project_id: i64, number: i64) -> BTreeSet<Row> {
        let reworks = format!(
            "SELECT id, rework FROM runs WHERE project_id = ?1 AND work_item = ?2
                AND rework IS NOT NULL AND {OF_ITS_TRACKER}"
        );
        let reworks: Vec<(i64, String)> = self.rows(&reworks, [project_id, number], |r| {
            Ok((r.get(0)?, r.get(1)?))
        });
        let mut fixed = BTreeSet::new();
        for (run, rework) in reworks {
            let Ok(rework) = serde_json::from_str::<Rework>(&rework) else {
                eprintln!("run {run} has unreadable rows to rework");
                continue;
            };
            // A Retry stage leaves several agents, each with its own results. The latest wins.
            let outcomes = |stage: &str| {
                let agents = "SELECT id FROM agents WHERE run_id = ?1 AND stage = ?2
                    ORDER BY id DESC";
                let agents: Vec<i64> = self.rows(agents, params![run, stage], |r| r.get(0));
                let outcomes = agents.into_iter().filter_map(|id| self.outcome_of(run, id));
                outcomes.collect::<Vec<_>>()
            };
            let is_pushed = outcomes("push").iter().any(|o| o.status == Status::Done);
            let results: Vec<_> = outcomes("rework")
                .into_iter()
                .flat_map(|o| o.rows)
                .collect();
            for (place, picked) in (1..).zip(rework.rows) {
                let result = results.iter().find(|result| result.row == place);
                let is_fixed = result.is_some_and(|result| result.result == RowEnd::Fixed);
                if is_fixed && (is_pushed || matches!(picked.row, Row::Finding { .. })) {
                    fixed.insert(picked.row);
                }
            }
        }
        fixed
    }

    fn parked_findings(&self, project_id: i64, number: i64) -> Vec<ParkedFinding> {
        let ended = format!(
            "SELECT id FROM runs WHERE project_id = ?1 AND work_item = ?2
                AND state IN ('stopped', 'finished') AND {OF_ITS_TRACKER} ORDER BY id"
        );
        let ended: Vec<i64> = self.rows(&ended, [project_id, number], |r| r.get(0));
        let mut parked = vec![];
        for run in ended.into_iter().filter_map(|id| self.run(id)) {
            let review = self.review_of(&run);
            for (number, finding, judgment, reason) in review.parked() {
                let judgment = Some(Judgment {
                    reason: reason.into(),
                    ..judgment.clone()
                });
                let finding = Finding {
                    judgment,
                    ..finding.clone()
                };
                parked.push(ParkedFinding {
                    run: run.id,
                    number,
                    finding,
                });
            }
        }
        parked
    }
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
) -> Result<Json<Value>, Failure> {
    let item = poll::last_read(&state, project_id, number).ok_or_else(|| {
        let message = format!("#{number} is not on the board");
        refuse(StatusCode::NOT_FOUND, message)
    })?;
    let fixed = state.fixed_rows(project_id, number);
    let mut findings = state.parked_findings(project_id, number);
    findings.retain(|parked| {
        let (run, number) = (parked.run, parked.number);
        !fixed.contains(&Row::Finding { run, number })
    });
    let threads = item.threads.unwrap_or_default().into_iter();
    let threads: Vec<_> = threads
        .map(|thread| {
            let id = thread.id.clone();
            let addressed = fixed.contains(&Row::Thread { id });
            ListedThread { thread, addressed }
        })
        .collect();
    Ok(Json(json!({"findings": findings, "threads": threads})))
}
