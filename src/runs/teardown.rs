//! The end of a work item's worktree: unasked once its pull requests are merged, or on the dev's
//! click.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::time::timeout;

use super::{
    Chore, OF_ITS_TRACKER, OwnChore, Planting, Run, WORKTREES, git, git_worktree, is_worktree,
    port_gets, run_chore, worktree_of,
};
use crate::farmhands::Farmhand;
use crate::holds::Holds;
use crate::inbox;
use crate::poll::{self, Tracker};
use crate::projects::{AppState, Failure, refuse, run_command, run_git_remote};
use crate::stages::Stage;
use crate::stream::Status;
use crate::work_items::{LinkedPullRequest, WorkItem};

/// The merged pull requests of a work item, as a teardown was due for them or a run start found them.
/// Those of a `past` row were merged before the latest run began, so they say nothing about that
/// run's worktree.
pub const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS merges (
        project_id INTEGER NOT NULL,
        tracker_url TEXT NOT NULL,
        work_item INTEGER NOT NULL,
        pull_requests TEXT NOT NULL,
        past INTEGER NOT NULL,
        PRIMARY KEY (project_id, tracker_url, work_item, pull_requests)
    );";

const CHECK_LIMIT: Duration = Duration::from_secs(20);

const ALL_MERGED: &str =
    "Every pull request of this work item is merged, and its worktree is still there.";
const NOT_SEEN_MERGED: &str = "This work item is done or closed, but the factory has not seen every pull request of it merged, so its worktree stays until you tear it down.";
const OPEN_AGAIN: &str = "This work item is open again. Its worktree is still there.";

/// What becomes of `runs.removal`, which a plain teardown has from its `git worktree remove` to its end.
/// `cut off` outlives a later plain teardown, until `settle_left_branch` has dealt with the branch.
const BEGUN: &str = "COALESCE(removal, 'under way')";
const ENDED: &str = "NULLIF(removal, 'under way')";
const SETTLED: &str = "NULL";

/// The work that is on no remote.
#[derive(Serialize)]
pub struct Unsaved {
    /// As `git status` lists them, with what the factory's own ignore rule hides from it, and each
    /// worktree inside this one.
    uncommitted: Vec<String>,
    /// Commits that go with the worktree: on no branch of the clone, or in a submodule.
    lost: Vec<String>,
    /// Commits that a branch of the clone keeps.
    commits: Vec<String>,
}

impl Unsaved {
    fn is_empty(&self) -> bool {
        self.uncommitted.is_empty() && self.lost.is_empty() && self.commits.is_empty()
    }

    fn described(&self) -> String {
        let list = |title: &str, lines: &[String]| {
            if lines.is_empty() {
                return String::new();
            }
            format!("\n\n{title}:\n\n```text\n{}\n```", lines.join("\n"))
        };
        list("Uncommitted", &self.uncommitted)
            + &list("Committed on no branch or in a submodule", &self.lost)
            + &list("Not on the remote", &self.commits)
    }
}

/// The same for the same pull requests, whatever order the tracker lists them in. `None` while one
/// is open, and without any.
fn merge_of(item: &WorkItem) -> Option<String> {
    let closed = item.closed_pull_requests();
    let handles: BTreeSet<&str> = closed.map(|pr| pr.handle.as_str()).collect();
    (!item.has_open_pull_request() && !handles.is_empty()).then(|| json!(handles).to_string())
}

impl AppState {
    /// The work items whose folder of a working run is there.
    pub fn worktrees(&self, project_id: i64) -> BTreeSet<i64> {
        let project = self.project(project_id);
        let place = project.and_then(|p| Some((Tracker::of(&p)?, p.clone_path)));
        let Some((tracker, clone_path)) = place else {
            return BTreeSet::new();
        };
        let worked_on = format!(
            "SELECT DISTINCT work_item FROM runs
             WHERE project_id = ?1 AND branch IS NOT NULL AND {OF_ITS_TRACKER}"
        );
        let worked_on: Vec<i64> = self.rows(&worked_on, [project_id], |r| r.get(0));
        let has_worktree = |number: &i64| {
            let stage = Stage::Teardown;
            worktree_of(self, &clone_path, project_id, &tracker, *number, stage).exists()
        };
        worked_on.into_iter().filter(has_worktree).collect()
    }

    /// The work items whose teardown waits or runs.
    pub fn torn_down(&self, project_id: i64) -> BTreeSet<i64> {
        let chores = self.chores.lock().unwrap();
        let teardowns = chores.iter().filter(|((project, _), chore)| {
            *project == project_id && chore.stage == Stage::Teardown
        });
        teardowns.map(|((_, number), _)| *number).collect()
    }

    /// Whether the merge is a past one. `None` is a new merge: one of its pull requests is in no stored
    /// one. Each is looked up alone, since the ones that the project counts can change.
    fn known_merge(&self, project_id: i64, number: i64, merge: &str) -> Option<bool> {
        let known = format!(
            "SELECT (SELECT MAX(past) FROM merges, json_each(pull_requests) AS stored
                WHERE project_id = ?1 AND work_item = ?2 AND {OF_ITS_TRACKER}
                    AND stored.value = linked.value)
             FROM json_each(?3) AS linked"
        );
        let known = self.rows(&known, params![project_id, number, merge], |r| r.get(0));
        let known: Option<Vec<bool>> = known.into_iter().collect();
        known.map(|past| !past.contains(&false))
    }

    fn store_merge(&self, run: &Run, merge: &str, past: bool) -> rusqlite::Result<()> {
        let project = &run.project;
        self.db.lock().unwrap().execute(
            "INSERT OR REPLACE INTO merges (project_id, tracker_url, work_item, pull_requests, past)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project.id, project.tracker_url, run.number, merge, past],
        )?;
        Ok(())
    }

    /// Whether it could store that a teardown was due for `merged`.
    fn store_due(&self, run: &Run, merged: &BTreeMap<String, String>) -> bool {
        let merge = json!(merged.keys().collect::<Vec<_>>()).to_string();
        let stored = self.store_merge(run, &merge, false);
        if let Err(e) = &stored {
            eprintln!("could not store the merge of #{}: {e}", run.number);
        }
        stored.is_ok()
    }

    /// For a new run in the worktree: what was merged before it does not end its worktree. `as_read` is
    /// `item` with the pull requests of the other projects, which can count here later.
    pub(super) async fn leave_merges_behind(
        &self,
        run: &Run,
        item: &WorkItem,
        as_read: &WorkItem,
    ) -> rusqlite::Result<()> {
        inbox::close_teardown_notice(&self.db.lock().unwrap(), run.project.id, run.number, "")?;
        if item.has_open_pull_request() {
            return Ok(());
        }
        let closed = as_read.closed_pull_requests().map(|pr| pr.handle.as_str());
        let merged: BTreeSet<&str> = match run.tracker.merges(as_read).await {
            // One that was closed without a merge can still be merged for this run.
            Ok(heads) => {
                let merged = closed.zip(heads).filter(|(_, head)| head.is_some());
                merged.map(|(handle, _)| handle).collect()
            }
            Err(_) => closed.collect(),
        };
        if merged.is_empty() {
            return Ok(());
        }
        self.store_merge(run, &json!(merged).to_string(), true)
    }

    /// Whether a teardown came after the run's last setup, so the app's data may be gone.
    pub(super) fn is_partly_torn_down(&self, run: i64) -> bool {
        let last = "SELECT stage = 'teardown' FROM agents
             WHERE run_id = ?1 AND stage IN ('setup', 'teardown') ORDER BY id DESC LIMIT 1";
        self.rows(last, [run], |r| r.get(0)).first() == Some(&true)
    }

    /// Not during a run, and not after a script or skill that failed: nothing retries by itself.
    pub fn can_tear_down_unasked(&self, project: i64, number: i64) -> bool {
        let run = self.last_working_run(project, number);
        run.is_some_and(|run| !self.is_partly_torn_down(run.id))
            && !self.unfinished_runs(project).contains_key(&number)
    }

    pub fn check_idle(&self, project: i64, number: i64) -> Result<(), Failure> {
        let planting = self.planting.lock().unwrap();
        self.check_idle_with(&planting, &self.chores.lock().unwrap(), project, number)
    }

    fn check_idle_with(
        &self,
        planting: &BTreeMap<(i64, i64), Planting>,
        chores: &BTreeMap<(i64, i64), Chore>,
        project: i64,
        number: i64,
    ) -> Result<(), Failure> {
        self.check_not_removing(project)?;
        if let Some(chore) = chores.get(&(project, number)) {
            return Err(chore.in_the_way());
        }
        if planting.contains_key(&(project, number))
            || self.unfinished_runs(project).contains_key(&number)
        {
            let message = format!("#{number} has an unfinished run. Finish or stop it first");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        Ok(())
    }

    /// Keeps every run and every other chore away from the worktree until `end_chore`.
    fn claim_worktree(&self, run: &Run) -> Result<(), Failure> {
        let (project, number) = (run.project.id, run.number);
        let planting = self.planting.lock().unwrap();
        let mut chores = self.chores.lock().unwrap();
        self.check_idle_with(&planting, &chores, project, number)?;
        let chore = Chore {
            run: run.id,
            stage: Stage::Teardown,
            agent: None,
        };
        chores.insert((project, number), chore);
        Ok(())
    }

    /// Gives the run the teardown that the project has now, and waits for a farmhand if that one
    /// needs any. The dev can change it during the wait. The other one is what a click agreed to lose,
    /// and is there only after a wait.
    async fn farmhand_for_teardown(
        self: &Arc<Self>,
        run: &mut Run,
        asked: bool,
    ) -> (Option<Farmhand>, Option<Unsaved>) {
        self.take_latest_teardown(run).await;
        if !run.needs_farmhand(Stage::Teardown) {
            return (None, None);
        }
        let mut farmhand = self.ask_for_farmhand(run.request(false));
        poll::refresh(self, run.project.id);
        if let Ok(farmhand) = farmhand.try_recv() {
            return (Some(farmhand), None);
        }
        // When this check fails, so did the one in the confirm, and the dev went on without it.
        let agreed = if asked {
            unsaved_now(run).await.ok()
        } else {
            None
        };
        let farmhand = farmhand.await.ok();
        self.take_latest_teardown(run).await;
        let farmhand = farmhand.filter(|_| run.needs_farmhand(Stage::Teardown));
        (farmhand, agreed)
    }

    /// For a click: a restart finds the mark, but neither the line nor a plain teardown under way.
    pub(super) fn mark_teardown(&self, run: i64, asked: bool) {
        let mark = "UPDATE runs SET teardown_asked = ?1 WHERE id = ?2";
        let marked = self.db.lock().unwrap().execute(mark, params![asked, run]);
        if let Err(e) = marked {
            eprintln!("could not store the asked teardown of run {run}: {e}");
        }
    }

    /// `removal` is `BEGUN`, `ENDED` or `SETTLED`.
    fn mark_removal(&self, run: i64, removal: &str) {
        let mark = format!("UPDATE runs SET removal = {removal} WHERE id = ?1");
        if let Err(e) = self.db.lock().unwrap().execute(&mark, [run]) {
            eprintln!("could not store the worktree removal of run {run}: {e}");
        }
    }

    /// None in a plain folder, which a teardown that was cut off can leave: git there acts on the clone.
    async fn take_latest_teardown(&self, run: &mut Run) {
        let is_worktree = is_worktree(&run.worktree).await;
        let project = self.project(run.project.id).filter(|_| is_worktree);
        run.project.settings.worktree_teardown = project.and_then(|p| p.settings.worktree_teardown);
    }

    /// Turns the claim into the project's own teardown. `None` when the project has none.
    fn start_own_teardown(
        &self,
        run: &mut Run,
        farmhand: Option<Farmhand>,
    ) -> Result<Option<OwnChore>, String> {
        if run.project.settings.worktree_teardown.is_none() {
            return Ok(None);
        }
        let mut chores = self.chores.lock().unwrap();
        let own = self.start_chore(&mut chores, run, Stage::Teardown, farmhand);
        own.map(Some)
            .map_err(|e| format!("the teardown could not start: not saved: {e}"))
    }

    fn stopped_by(&self, run: i64) -> Option<String> {
        let stopped_by = "SELECT stopped_by FROM runs WHERE id = ?1 AND stopped_by IS NOT NULL";
        self.rows(stopped_by, [run], |r| r.get(0)).pop()
    }

    fn report_teardown(&self, run: &Run, body: &str) {
        let mut paragraphs = Vec::from_iter(self.stopped_by(run.id));
        paragraphs.push(body.into());
        let body = paragraphs.join("\n\n");
        let mut db = self.db.lock().unwrap();
        if let Err(e) = inbox::set_teardown_notice(&mut db, run.project.id, run.number, &body) {
            eprintln!(
                "could not store the teardown notice of #{}: {e}",
                run.number
            );
        }
    }

    fn close_teardown(&self, project_id: i64, number: i64, ending: &str) {
        let db = self.db.lock().unwrap();
        if let Err(e) = inbox::close_teardown_notice(&db, project_id, number, ending) {
            eprintln!("could not close the teardown notice of #{number}: {e}");
        }
        let _ = self.changes.send(());
    }
}

/// After a restart that ended the teardown of the run.
pub(super) fn report_cut_off(state: &AppState, run: i64) {
    let Some(run) = state.run(run) else { return };
    let latest = run_with_worktree(state, run.project.id, run.number);
    if latest.is_ok_and(|latest| latest.id == run.id) {
        let body = "The factory restarted before the teardown ended, so the worktree may be torn down in part.";
        state.report_teardown(&run, body);
    }
}

/// After a restart. What the dev agreed to lose at the click can be out of date by now.
pub(super) fn drop_waiting(state: &AppState) {
    let waited = "SELECT id FROM runs WHERE teardown_asked";
    let waited: Vec<i64> = state.rows(waited, [], |r| r.get(0));
    for id in waited {
        if let Some(run) = state.run(id).filter(|run| run.worktree.exists()) {
            let body = "The factory restarted before the teardown got done, and dropped it. The worktree folder is still there.";
            state.report_teardown(&run, body);
        }
        state.mark_teardown(id, false);
    }
}

/// After a restart: git can still be at work on them, or got done, or was killed too.
pub(super) fn mark_cut_off_removals(state: &AppState) {
    let mark = "UPDATE runs SET removal = 'cut off' WHERE removal = 'under way'";
    if let Err(e) = state.db.lock().unwrap().execute(mark, []) {
        eprintln!("could not store which worktree removals were cut off: {e}");
    }
}

/// Runs after each poll. Closes the Notices of folders that are gone, starts the teardowns that
/// are due, ends those that a restart cut off and raises a Notice for each worktree that is left behind.
// shortcut: with a worktree left behind, each poll reads a Hidden work item once more, and on Azure
// DevOps its closed pull requests, except the merged ones while its teardown waits; keep all answers
// once dozens of worktrees stay behind.
pub async fn look_after(state: &Arc<AppState>, id: i64) {
    let worktrees = state.worktrees(id);
    let noticed = state.teardown_notices(id);
    for number in noticed.difference(&worktrees) {
        state.close_teardown(id, *number, "");
    }
    let Some((tracker, mut items, holds)) = poll::latest(state, id, &worktrees) else {
        return;
    };
    settle_left_branches(state, id);
    let mut held_back = BTreeMap::new();
    for number in worktrees {
        let busy = state.unfinished_runs(id).contains_key(&number)
            || state.chores.lock().unwrap().contains_key(&(id, number));
        if busy {
            continue;
        }
        let Some(run) = state.last_working_run(id, number) else {
            continue;
        };
        let listed = items.remove(&number);
        let over = listed.as_ref().is_none_or(WorkItem::is_done);
        let item = listed_or_hidden(state, &tracker, (id, number), listed).await;
        let merge = item.as_ref().and_then(merge_of);
        let known = merge
            .as_ref()
            .and_then(|m| state.known_merge(id, number, m));
        let due = known == Some(false);
        // Every teardown that ends with its worktree there leaves a Notice, so a restart cut this off.
        let cut_off = due && !noticed.contains(&number) && !state.is_partly_torn_down(run.id);
        if let Some(item) = &item
            && merge.is_some()
            && (known.is_none() || cut_off)
        {
            let read_before = poll::held_back(state, id, number);
            let merged = merged_of(&tracker, &holds, (id, number), item, &read_before).await;
            if let Some(merged) = merged {
                // A failed read can have raised one of these. What a teardown reported stays.
                if noticed.contains(&number) {
                    for body in [ALL_MERGED, NOT_SEEN_MERGED, OPEN_AGAIN] {
                        state.close_teardown(id, number, body);
                    }
                }
                // All that count are merged, so no Notice below fits. A later poll looks again.
                if !holds.awaited(id, number, &merged).is_empty() {
                    held_back.insert(number, merged);
                    continue;
                }
                poll::let_go(state, id, number);
                if state.claim_worktree(&run).is_err() {
                    continue;
                }
                // Another teardown can have ended since the Notices were read.
                if cut_off && state.teardown_notices(id).contains(&number) {
                    state.end_chore(&run);
                    continue;
                }
                // Nothing retries by itself, and that teardown left its own Notice.
                if state.is_partly_torn_down(run.id) {
                    state.store_due(&run, &merged);
                    state.end_chore(&run);
                } else {
                    poll::refresh(state, id);
                    tokio::spawn(tear_down_unasked(state.clone(), run, merged));
                }
                continue;
            }
        }
        if noticed.contains(&number) {
            continue;
        }
        let body = if due {
            ALL_MERGED
        } else if over {
            // Even a merged one that is left out can still make the teardown due.
            if item.is_some_and(|item| item.pull_requests.is_empty())
                && !holds.guessed(id, number).is_empty()
            {
                held_back.insert(number, BTreeMap::new());
                continue;
            }
            NOT_SEEN_MERGED
        } else if state.stopped_by(run.id).is_some() {
            OPEN_AGAIN
        } else {
            continue;
        };
        state.report_teardown(&run, body);
        let _ = state.changes.send(());
    }
    poll::hold_back(state, id, &tracker, held_back);
}

/// As the project counts it. Every poll reads the work items that have a worktree, so one that is not
/// `listed` is Hidden.
async fn listed_or_hidden(
    state: &AppState,
    tracker: &Tracker,
    (id, number): (i64, i64),
    listed: Option<WorkItem>,
) -> Option<WorkItem> {
    if listed.is_some() {
        return listed;
    }
    let read = tracker.read_any(number).await;
    let item = read.unwrap_or_else(|e| {
        eprintln!("could not read the merge of #{number}: {e}");
        None
    });
    item.map(|item| state.own(id, item))
}

/// The last commit of each merged pull request, by handle, with the left-out ones, which are no new
/// merge when they count later. `None` while one that counts is not merged or cannot be read. A
/// merge is final, so none of `read_before` is read again.
async fn merged_of(
    tracker: &Tracker,
    holds: &Holds,
    (id, number): (i64, i64),
    item: &WorkItem,
    read_before: &BTreeMap<String, String>,
) -> Option<BTreeMap<String, String>> {
    let head_of = async |pull_request: &LinkedPullRequest| {
        if let Some(head) = read_before.get(&pull_request.handle) {
            return Some(head.clone());
        }
        let head = tracker.merge(pull_request).await;
        head.unwrap_or_else(|e| {
            eprintln!("could not read the merge of #{number}: {e}");
            None
        })
    };
    let mut merged = BTreeMap::new();
    for closed in item.closed_pull_requests() {
        merged.insert(closed.handle.clone(), head_of(closed).await?);
    }
    for left_out in holds.guessed(id, number) {
        // One that cannot be read counts as not merged.
        if let Some(head) = head_of(&left_out).await {
            merged.insert(left_out.handle, head);
        }
    }
    Some(merged)
}

/// `merged_of` for a teardown that was due and may have waited since. `None` when it is not due by
/// the latest poll. After a failed poll nobody can tell, so that is `None` too.
async fn still_due(
    state: &AppState,
    run: &Run,
    read_before: &BTreeMap<String, String>,
) -> Option<BTreeMap<String, String>> {
    let of @ (id, number) = run.of();
    // With a new Tracker URL, the project can have another run of the same number.
    let latest = run_with_worktree(state, id, number).ok()?;
    if latest.id != run.id {
        return None;
    }
    let (tracker, mut items, holds) = poll::latest(state, id, &BTreeSet::from([number]))?;
    let item = listed_or_hidden(state, &tracker, of, items.remove(&number)).await?;
    if state.known_merge(id, number, &merge_of(&item)?) == Some(true) {
        return None;
    }
    let merged = merged_of(&tracker, &holds, of, &item, read_before).await?;
    let is_due = holds.awaited(id, number, &merged).is_empty();
    is_due.then_some(merged)
}

async fn tear_down_unasked(state: Arc<AppState>, mut run: Run, merged: BTreeMap<String, String>) {
    // Before the checks, since the pull requests and the worktree can change while the teardown waits.
    let (farmhand, _) = state.farmhand_for_teardown(&mut run, false).await;
    // Without a Notice: the look after each good poll starts it again once it is due.
    let Some(merged) = still_due(&state, &run, &merged).await else {
        return state.end_chore(&run);
    };
    if !state.store_due(&run, &merged) {
        return state.end_chore(&run);
    }
    let heads = Vec::from_iter(merged.into_values());
    let unsaved = in_time(unsaved_in(&run, &heads)).await;
    let not_started = match unsaved {
        Ok(unsaved) if unsaved.is_empty() => match state.start_own_teardown(&mut run, farmhand) {
            Ok(own) => return tear_down(&state, run, own, false).await,
            Err(e) => e,
        },
        Ok(unsaved) => format!(
            "the worktree holds work that is nowhere else.{}",
            unsaved.described()
        ),
        Err(e) => format!("the factory could not check the worktree for unsaved work: {e}"),
    };
    let body = format!("Every pull request is merged, but nothing was torn down: {not_started}");
    state.report_teardown(&run, &body);
    state.end_chore(&run);
}

/// Takes the project's own teardown, or else the plain one, and ends the claim. `asked` is after the
/// dev's click, which takes uncommitted work along. Unasked, a check has just found no unsaved work.
async fn tear_down(state: &Arc<AppState>, run: Run, own: Option<OwnChore>, asked: bool) {
    let run = &Arc::new(run);
    poll::refresh(state, run.project.id);
    let (problem, halts) = if let Some(own) = own {
        // It decides for itself what goes, also after a plain one that was cut off.
        state.mark_removal(run.id, SETTLED);
        let (outcome, halts) = run_chore(state, run, own).await;
        let problem = match outcome.status {
            Status::Done => format!(
                "The teardown ended well, but the worktree is still there, in `{}`.",
                run.worktree.display()
            ),
            Status::Interrupted => "You stopped the teardown before it ended.".into(),
            _ => format!("The teardown failed. {}", outcome.summary),
        };
        (problem, halts)
    } else {
        let removed = remove(state, run, asked).await;
        state.mark_removal(run.id, ENDED);
        let e = removed.err().unwrap_or_default();
        (format!("The teardown failed. {e}"), vec![])
    };
    if run.worktree.exists() {
        state.report_teardown(run, &problem);
    } else {
        state.close_teardown(run.project.id, run.number, "");
    }
    state.end_chore(run);
    for halt in halts {
        let _ = halt.done.send(Ok(()));
    }
    if !run.worktree.exists() {
        check_port(state, run).await;
    }
}

async fn check_port(state: &AppState, run: &Run) {
    let Some(port) = run.port else { return };
    // A later run may have cut the worktree again by now, but with a port of its own.
    if port_gets(state, port, false).await {
        return;
    }
    let body = format!(
        "A worktree was torn down, but something still listens on its port {port}, most likely the project's app. Stop it by hand."
    );
    let stored =
        inbox::insert_port_notice(&state.db.lock().unwrap(), run.project.id, run.number, &body);
    if let Err(e) = stored {
        eprintln!("could not store the port notice of #{}: {e}", run.number);
    }
    let _ = state.changes.send(());
}

/// The branch stays when a commit of it would be lost, or when nobody can tell.
async fn remove(state: &AppState, run: &Run, asked: bool) -> Result<(), String> {
    let loses_commits = if asked {
        unsaved_now(run).await.map(|u| !u.commits.is_empty())
    } else {
        Ok(false)
    };
    let clone = &run.project.clone_path;
    let path = run.worktree.to_string_lossy();
    let mut remove = vec!["remove"];
    // Without force git refuses work that came after the check, but also every submodule.
    if asked
        || run.worktree.join(".gitmodules").exists()
        || kept_submodules(&path).await.is_ok_and(|kept| kept.exists())
    {
        remove.push("--force");
    }
    remove.push(&path);
    state.mark_removal(run.id, BEGUN);
    if let Err(e) = git_worktree(state, clone, &remove).await {
        if !asked || is_worktree(&run.worktree).await {
            return Err(e);
        }
        // Git forgets a worktree before it has deleted all of it, and then refuses what is left.
        tokio::fs::remove_dir_all(&run.worktree)
            .await
            .map_err(|left| format!("{e}\n\nCould not delete {path}: {left}"))?;
    }
    let branch = run.branch.as_deref().unwrap_or_default();
    let deleted = match loses_commits {
        Ok(true) => return Ok(()),
        Ok(false) => git(clone, &["branch", "-D", branch]).await,
        Err(e) => Err(e),
    };
    if let Err(e) = deleted {
        eprintln!("the branch {branch} stays: {e}");
    }
    Ok(())
}

/// Once git got done with the worktree of a plain teardown that a restart cut off, its branch is left.
fn settle_left_branches(state: &Arc<AppState>, id: i64) {
    let cut_off = || -> Vec<i64> {
        let cut_off = "SELECT id FROM runs WHERE project_id = ?1 AND removal = 'cut off'";
        state.rows(cut_off, [id], |r| r.get(0))
    };
    for run in cut_off().into_iter().filter_map(|run| state.run(run)) {
        // A later run went on in the branch, so it is not this teardown's any more.
        let latest = state.last_working_run(id, run.number);
        let is_latest = latest.is_some_and(|latest| latest.id == run.id);
        // Without the clone, as on a disk that is not mounted, nobody can tell what is gone.
        let is_gone = Path::new(&run.project.clone_path).exists() && !run.worktree.exists();
        if !is_latest || !is_gone || state.claim_worktree(&run).is_err() {
            continue;
        }
        // The look after the poll before can have ended since the first read.
        if cut_off().contains(&run.id) {
            tokio::spawn(settle_left_branch(state.clone(), run));
        } else {
            state.end_chore(&run);
        }
    }
}

async fn settle_left_branch(state: Arc<AppState>, run: Run) {
    // While git has the worktree on record, it refuses to delete the branch.
    let path = run.worktree.to_string_lossy();
    let _ = git_worktree(&state, &run.project.clone_path, &["remove", &path]).await;
    if let Err(why) = delete_saved_branch(&run).await {
        let branch = run.branch.as_deref().unwrap_or_default();
        let body = format!(
            "The factory restarted during a teardown. The worktree is gone, but its local branch `{branch}` is still in the clone: {why}\n\nThe next run on this work item goes on in that branch. If you need none of its commits, delete it with `git branch -D {branch}`."
        );
        let db = state.db.lock().unwrap();
        if let Err(e) = inbox::insert_branch_notice(&db, run.project.id, run.number, &body) {
            eprintln!("could not store the branch notice of #{}: {e}", run.number);
        }
    }
    state.mark_removal(run.id, SETTLED);
    state.end_chore(&run);
}

/// An error says why the branch stays. The worktree is gone, so only the clone can tell.
async fn delete_saved_branch(run: &Run) -> Result<(), String> {
    let clone = &run.project.clone_path;
    let branch = run.branch.as_deref().unwrap_or_default();
    let not_checked = |e| format!("the factory could not check its commits: {e}");
    let list = ["-C", clone, "branch", "--list", branch];
    let listed = run_command("git", &list).await.map_err(not_checked)?;
    if listed.is_empty() {
        return Ok(());
    }
    let check = async {
        let saved = saved_heads(run, &merged_heads(run).await?).await?;
        not_saved_in(clone, &[&local_branch(run), "--not"], &saved).await
    };
    let not_saved = in_time(check).await.map_err(not_checked)?;
    if !not_saved.is_empty() {
        let commits = not_saved.join("\n");
        return Err(format!(
            "it has commits that are not on the remote.\n\n```text\n{commits}\n```"
        ));
    }
    let deleted = git(clone, &["branch", "-D", branch]).await;
    deleted.map_err(|e| format!("git could not delete it: {e}"))
}

fn local_branch(run: &Run) -> String {
    format!("refs/heads/{}", run.branch.as_deref().unwrap_or_default())
}

/// The commits that hold saved work: those of the remote's default branch and of the run's own remote
/// branch, which the clone has after this, and `merged`.
async fn saved_heads(run: &Run, merged: &[String]) -> Result<Vec<String>, String> {
    let clone = &run.project.clone_path;
    let branch = local_branch(run);
    let on_remote = run_git_remote(clone, &["ls-remote", "origin", "HEAD", &branch]).await?;
    let (mut saved, refs): (Vec<&str>, Vec<&str>) =
        on_remote.lines().filter_map(|l| l.split_once('\t')).unzip();
    // The clone needs the commits to compare with, but no ref to them: two teardowns at once would
    // fight over it.
    let mut fetch = vec!["fetch", "--quiet", "--no-write-fetch-head", "--refmap="];
    fetch.push("origin");
    run_git_remote(clone, &[&fetch[..], &refs].concat()).await?;
    for head in merged {
        // The remote may not have it any more. A commit that the clone lacks is just no help.
        let _ = run_git_remote(clone, &[&fetch[..], &[head]].concat()).await;
        saved.push(head);
    }
    Ok(saved.into_iter().map(String::from).collect())
}

/// The commits of `range`, which ends with what to leave out, without those that `saved` holds.
async fn not_saved_in(
    folder: &str,
    range: &[&str],
    saved: &[String],
) -> Result<Vec<String>, String> {
    let mut log = vec!["-C", folder, "log", "--ignore-missing", "--format=%h %s"];
    log.extend(range);
    log.extend(saved.iter().map(String::as_str));
    let commits = run_command("git", &log).await?;
    Ok(commits.lines().map(String::from).collect())
}

/// `merged` is the last commit of each merged pull request. A squash merge leaves those commits on
/// no branch, but their work is on the default branch.
async fn unsaved_in(run: &Run, merged: &[String]) -> Result<Unsaved, String> {
    let worktree = run.worktree.to_string_lossy();
    if !is_worktree(&run.worktree).await {
        return Err(format!("{worktree} is not a git worktree"));
    }
    let lines = |text: String| text.lines().map(String::from).collect::<Vec<_>>();
    let branch = local_branch(run);
    let saved = saved_heads(run, merged).await?;
    let mut lost = not_saved_in(&worktree, &["HEAD", "--not", "--branches"], &saved).await?;
    let mut commits = not_saved_in(&worktree, &["HEAD", &branch, "--not"], &saved).await?;
    commits.retain(|commit| !lost.contains(commit));
    for repository in submodule_repositories(&worktree).await? {
        let repository = repository.to_string_lossy();
        // The checkout that the repository names may be gone.
        let mut log = vec!["--git-dir", &repository, "--work-tree", &repository, "log"];
        log.extend(["--format=%h %s", "HEAD", "--exclude=refs/tags/*", "--all"]);
        log.extend(["--not", "--remotes"]);
        lost.extend(lines(run_command("git", &log).await?));
    }

    // Last, so that work which came during the calls to the remote counts.
    let mut uncommitted = uncommitted(&worktree).await?;
    let in_submodule = format!(
        "changed=$(git {STATUS}) || exit
        test -z \"$changed\" || printf '%s\\n' \"$changed\" |
            while IFS= read -r line; do printf '%s: %s\\n' \"$displaypath\" \"$line\"; done"
    );
    uncommitted.extend(lines(in_submodules(&worktree, &in_submodule).await?));
    let nested = nested_worktrees(&run.worktree).await?;
    let mut hidden = hidden_by_the_factory(&worktree).await?;
    hidden.retain(|path| !nested.iter().any(|n| n == path.trim_end_matches('/')));
    uncommitted.extend(hidden.iter().map(|path| format!("?? {path}")));
    let of_its_own = |path| format!("a git worktree of its own: {path}");
    uncommitted.extend(nested.iter().map(of_its_own));
    Ok(Unsaved {
        uncommitted,
        lost,
        commits,
    })
}

/// The options show what the dev's own git settings hide.
const STATUS: &str =
    "-c core.quotePath=false status --porcelain --untracked-files=normal --ignore-submodules=none";

pub(super) async fn uncommitted(worktree: &str) -> Result<Vec<String>, String> {
    let mut status = vec!["-C", worktree];
    status.extend(STATUS.split(' '));
    let changes = run_command("git", &status).await?;
    Ok(changes.lines().map(String::from).collect())
}

/// The clone's exclude file counts in each of its worktrees too, so the rule for the factory's own
/// worktrees hides what an agent leaves there. Git lists a repository as one folder, and leaves
/// empty folders out.
async fn hidden_by_the_factory(worktree: &str) -> Result<Vec<String>, String> {
    let list = ["-c", "core.quotePath=false", "ls-files", "--others"];
    let ignored = ["--ignored", "--exclude-standard", "--", WORKTREES];
    let hidden = run_command("git", &[&["-C", worktree], &list[..], &ignored].concat()).await?;
    Ok(hidden.lines().map(String::from).collect())
}

/// Those that an agent made below its own, by their paths in it. Git deletes them with the outer one.
async fn nested_worktrees(worktree: &Path) -> Result<Vec<String>, String> {
    // Git lists real paths.
    let outer = std::fs::canonicalize(worktree)
        .map_err(|e| format!("could not read {}: {e}", worktree.display()))?;
    let path = worktree.to_string_lossy();
    let listed = run_command("git", &["-C", &path, "worktree", "list", "--porcelain"]).await?;
    let places = listed.lines().filter_map(|l| l.strip_prefix("worktree "));
    let nested = places.filter_map(|place| {
        let below = Path::new(place).strip_prefix(&outer).ok()?;
        let is_there = below != Path::new("") && Path::new(place).exists();
        is_there.then(|| below.display().to_string())
    });
    Ok(nested.collect())
}

async fn in_submodules(worktree: &str, script: &str) -> Result<String, String> {
    let each = ["submodule", "--quiet", "foreach", "--recursive", script];
    run_command("git", &[&["-C", worktree], &each[..]].concat()).await
}

/// All that go with the worktree, with their local branches and stashes. Git keeps the repository
/// of a submodule that is no longer checked out.
async fn submodule_repositories(worktree: &str) -> Result<BTreeSet<PathBuf>, String> {
    let checked_out = in_submodules(worktree, "git rev-parse --absolute-git-dir").await?;
    let mut found = checked_out.lines().map(PathBuf::from).collect();
    let kept = kept_submodules(worktree).await?;
    repositories_in(&kept, &mut found)
        .map_err(|e| format!("could not read {}: {e}", kept.display()))?;
    Ok(found)
}

async fn kept_submodules(worktree: &str) -> Result<PathBuf, String> {
    let find = ["rev-parse", "--path-format=absolute", "--git-path"];
    let find = [&["-C", worktree], &find[..], &["modules"]].concat();
    let folder = run_command("git", &find).await?;
    Ok(folder.trim_end().into())
}

fn repositories_in(folder: &Path, found: &mut BTreeSet<PathBuf>) -> std::io::Result<()> {
    if !folder.is_dir() {
        return Ok(());
    }
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.join("HEAD").is_file() {
            repositories_in(&path.join("modules"), found)?;
            found.insert(path);
        } else {
            repositories_in(&path, found)?;
        }
    }
    Ok(())
}

/// What the dev would lose with a Tear down right now.
async fn unsaved_now(run: &Run) -> Result<Unsaved, String> {
    in_time(async { unsaved_in(run, &merged_heads(run).await?).await }).await
}

async fn merged_heads(run: &Run) -> Result<Vec<String>, String> {
    let merges = match run.tracker.read_any(run.number).await? {
        Some(item) => run.tracker.merges(&item).await?,
        None => vec![],
    };
    Ok(merges.into_iter().flatten().collect())
}

async fn nothing_new_since(run: &Run, agreed: Option<Unsaved>) -> Result<(), String> {
    let Some(agreed) = agreed else { return Ok(()) };
    let mut new = unsaved_now(run).await.map_err(|e| {
        format!("the factory could not check the worktree for unsaved work again: {e}")
    })?;
    new.uncommitted.retain(|l| !agreed.uncommitted.contains(l));
    new.lost.retain(|l| !agreed.lost.contains(l));
    new.commits.retain(|l| !agreed.commits.contains(l));
    if new.is_empty() {
        return Ok(());
    }
    let new = new.described();
    Err(format!(
        "work came into the worktree while the teardown waited for a farmhand.{new}"
    ))
}

/// The dev waits for the check, so it gives up long before a `git` or `gh` call reaches its limit.
async fn in_time<T>(check: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    timeout(CHECK_LIMIT, check).await.unwrap_or_else(|_| {
        let limit = CHECK_LIMIT.as_secs();
        Err(format!("The check took longer than {limit} seconds."))
    })
}

fn run_with_worktree(state: &AppState, project_id: i64, number: i64) -> Result<Run, Failure> {
    let run = state.last_working_run(project_id, number);
    run.filter(|run| run.worktree.exists()).ok_or_else(|| {
        let message = format!("#{number} has no worktree");
        refuse(StatusCode::NOT_FOUND, message)
    })
}

pub async fn unsaved(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
) -> Result<Json<Value>, Failure> {
    let run = run_with_worktree(&state, project_id, number)?;
    let unsaved = unsaved_now(&run).await;
    unsaved
        .map(|unsaved| Json(json!(unsaved)))
        .map_err(|e| refuse(StatusCode::BAD_GATEWAY, e))
}

pub async fn start(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let mut run = run_with_worktree(&state, project_id, number)?;
    state.claim_worktree(&run)?;
    state.mark_teardown(run.id, true);
    tokio::spawn(async move {
        let (farmhand, agreed) = state.farmhand_for_teardown(&mut run, true).await;
        let started = match nothing_new_since(&run, agreed).await {
            Ok(()) => state.start_own_teardown(&mut run, farmhand),
            Err(e) => Err(e),
        };
        match started {
            Ok(own) => tear_down(&state, run, own, true).await,
            Err(e) => {
                state.report_teardown(&run, &format!("Nothing was torn down: {e}"));
                state.end_chore(&run);
            }
        }
    });
    Ok(Json(json!({})))
}
