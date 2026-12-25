//! What the runs of a work item left to fix, which the Fix dialog lists, and the run that fixes it.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{OF_ITS_TRACKER, git, start_run};
use crate::poll;
use crate::projects::{AppState, Failure, bad_request, refuse, run_command};
use crate::review::{Finding, Judgment};
use crate::run_settings::RunSettings;
use crate::stages::Stage;
use crate::stream::{Outcome, RowEnd, RowResult, Status};
use crate::work_items::Thread;

/// What a rework run was started with, as its run stores it.
#[derive(Serialize, Deserialize)]
pub struct Rework {
    rows: Vec<Picked>,
    /// The dev's, for no row in particular.
    #[serde(default)]
    pub instructions: String,
    /// The last commit of the branch before the run. Empty until the run begins.
    #[serde(default)]
    pub base: String,
    /// An earlier run stopped before its push, so the remote branch lacks `base`.
    #[serde(default)]
    pub unpushed: bool,
}

#[derive(Serialize, Deserialize)]
struct Picked {
    #[serde(flatten)]
    row: Row,
    #[serde(default)]
    instruction: String,
    /// The dev wants it explained before anything is done about it.
    #[serde(default)]
    details: bool,
    /// The finding or the thread as the list had it. From the host, whatever the page sends.
    #[serde(default)]
    subject: Value,
}

#[derive(Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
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

impl Rework {
    /// `None` in any other run.
    pub(super) fn stored(json: Option<String>) -> Option<Rework> {
        serde_json::from_str(&json?).ok()
    }

    /// The rows for the agent that fixes them, each with the number that its `RowResult` names.
    pub fn numbered(&self) -> Vec<Value> {
        let rows = (1..).zip(&self.rows);
        rows.map(|(place, picked): (usize, _)| {
            let kind = match picked.row {
                Row::Finding { .. } => "finding",
                Row::Thread { .. } => "thread",
            };
            json!({"row": place, "instruction": picked.instruction, "details": picked.details,
                (kind): picked.subject})
        })
        .collect()
    }

    pub fn ended(&self, results: &[RowResult]) -> String {
        let rows = (1..).zip(&self.rows);
        rows.map(|(place, Picked { row, subject, .. })| {
            let what = match row {
                Row::Finding { .. } => format!("{} ({})", subject["title"], subject["file"]),
                Row::Thread { .. } => format!("the review thread {}", subject["url"]),
            };
            let line = match results.iter().find(|result| result.row == place) {
                Some(result) => format!("{what} {}: {}", result.result.name(), result.reason),
                None => format!("{what} has no result"),
            };
            // An agent's words could otherwise read as a prompt's own.
            let words: Vec<_> = line.split_whitespace().collect();
            format!("  - {}\n", words.join(" "))
        })
        .collect()
    }
}

/// Fetches `source` of the remote into a ref of its own, since any other fetch in the clone rewrites
/// FETCH_HEAD. The caller deletes it.
pub(super) async fn fetch(at: &str, worktree: &Path, source: &str) -> Result<String, String> {
    let name = worktree.file_name().unwrap_or_default().to_string_lossy();
    let head = format!("refs/agents_farm/{name}");
    let fetched = format!("+{source}:{head}");
    git(at, &["fetch", "--quiet", "origin", &fetched]).await?;
    Ok(head)
}

pub(super) async fn last_commit(worktree: &Path) -> Result<String, String> {
    let head = ["-C", &worktree.to_string_lossy(), "rev-parse", "HEAD"];
    Ok(run_command("git", &head).await?.trim().into())
}

/// Takes over the commits that only the remote branch has, and returns the last commit and whether
/// the remote branch lacks it.
pub(super) async fn catch_up(worktree: &Path, branch: &str) -> Result<(String, bool), Failure> {
    let failed = |e| refuse(StatusCode::BAD_GATEWAY, e);
    let path = worktree.to_string_lossy();
    let source = format!("refs/heads/{branch}");
    let head = fetch(&path, worktree, &source).await.map_err(failed)?;
    let merged = git(&path, &["merge", "--quiet", "--ff-only", &head]).await;
    let on_remote = run_command("git", &["-C", &path, "rev-parse", &head]).await;
    let _ = git(&path, &["update-ref", "-d", &head]).await;
    merged.map_err(|e| {
        let message = format!(
            "The remote branch {branch} has commits that the worktree {path} cannot take over without a merge. Merge them into the local branch, then press Fix again.\n\n{e}"
        );
        refuse(StatusCode::CONFLICT, message)
    })?;
    let last = last_commit(worktree).await.map_err(failed)?;
    let unpushed = on_remote.map_err(failed)?.trim() != last;
    Ok((last, unpushed))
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

    /// Of every agent that the stage had, the latest first: a Retry stage leaves several, each with
    /// its own results.
    pub(super) fn outcomes_of(&self, run: i64, stage: Stage) -> impl Iterator<Item = Outcome> {
        let agents = "SELECT id FROM agents WHERE run_id = ?1 AND stage = ?2 ORDER BY id DESC";
        let agents: Vec<i64> = self.rows(agents, params![run, stage.name()], |r| r.get(0));
        let outcomes = agents.into_iter();
        outcomes.filter_map(move |agent| self.outcome_of(run, agent))
    }

    /// The first one for a row counts.
    pub(super) fn row_results(&self, run: i64) -> Vec<RowResult> {
        let outcomes = self.outcomes_of(run, Stage::Rework);
        outcomes.flat_map(|outcome| outcome.rows).collect()
    }

    /// The rows that the rework runs of a work item fixed. A thread counts once its fix is pushed,
    /// which a later run does too: the commit stays on the branch.
    fn fixed_rows(&self, project_id: i64, number: i64) -> BTreeSet<Row> {
        let reworks = format!(
            "SELECT id, rework FROM runs WHERE project_id = ?1 AND work_item = ?2
                AND rework IS NOT NULL AND {OF_ITS_TRACKER} ORDER BY id DESC"
        );
        let reworks: Vec<(i64, String)> = self.rows(&reworks, [project_id, number], |r| {
            Ok((r.get(0)?, r.get(1)?))
        });
        let mut fixed = BTreeSet::new();
        let mut is_pushed = false;
        for (run, rework) in reworks {
            let Ok(rework) = serde_json::from_str::<Rework>(&rework) else {
                eprintln!("run {run} has unreadable rows to rework");
                continue;
            };
            let mut pushes = self.outcomes_of(run, Stage::Push);
            is_pushed |= pushes.any(|push| push.status == Status::Done);
            let results = self.row_results(run);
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

    fn left_to_fix(&self, project_id: i64, number: i64) -> Result<LeftToFix, Failure> {
        let item = poll::last_read(self, project_id, number).ok_or_else(|| {
            let message = format!("#{number} is not on the board");
            refuse(StatusCode::NOT_FOUND, message)
        })?;
        let fixed = self.fixed_rows(project_id, number);
        let mut findings = self.parked_findings(project_id, number);
        findings.retain(|parked| {
            let (run, number) = (parked.run, parked.number);
            !fixed.contains(&Row::Finding { run, number })
        });
        let threads = item.threads.unwrap_or_default().into_iter();
        let threads = threads
            .map(|thread| {
                let id = thread.id.clone();
                let addressed = fixed.contains(&Row::Thread { id });
                ListedThread { thread, addressed }
            })
            .collect();
        Ok(LeftToFix { findings, threads })
    }
}

#[derive(Serialize)]
pub struct LeftToFix {
    findings: Vec<ParkedFinding>,
    threads: Vec<ListedThread>,
}

impl LeftToFix {
    fn subject_of(&self, row: &Row) -> Option<Value> {
        match row {
            Row::Finding { run, number } => {
                let mut findings = self.findings.iter();
                let parked = findings.find(|f| f.run == *run && f.number == *number)?;
                Some(json!(parked.finding))
            }
            Row::Thread { id } => {
                let listed = self.threads.iter().find(|t| t.thread.id == *id)?;
                Some(json!(listed.thread))
            }
        }
    }
}

pub async fn list(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
) -> Result<Json<LeftToFix>, Failure> {
    state.left_to_fix(project_id, number).map(Json)
}

#[derive(Deserialize)]
pub struct Fix {
    settings: RunSettings,
    #[serde(flatten)]
    rework: Rework,
}

pub async fn start(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    Json(Fix {
        settings,
        mut rework,
    }): Json<Fix>,
) -> Result<Json<Value>, Failure> {
    if rework.rows.is_empty() && rework.instructions.trim().is_empty() {
        return Err(bad_request("Pick a row or write an instruction"));
    }
    let left = state.left_to_fix(project_id, number)?;
    for picked in &mut rework.rows {
        picked.subject = left.subject_of(&picked.row).ok_or_else(|| {
            let message = "A picked row is no longer in the list";
            refuse(StatusCode::CONFLICT, message)
        })?;
    }
    start_run(
        state,
        project_id,
        number,
        Stage::Rework,
        settings,
        Some(rework),
    )
    .await
}
