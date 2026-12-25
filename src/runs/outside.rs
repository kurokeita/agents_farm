//! Stops the runs whose work item changed in the tracker so that they make no sense any more.

use std::sync::Arc;

use axum::Json;
use axum::http::StatusCode;

use super::{OF_ITS_TRACKER, Run, Stop, end_early};
use crate::inbox::STOPPED_OUTSIDE;
use crate::poll;
use crate::projects::{AppState, Failure, refuse};
use crate::stages::Stage;
use crate::work_items::{Edit, Owner, READY_FOR_HUMAN, WorkItem};

pub struct Begun {
    run: i64,
    number: i64,
    triages: bool,
    /// False for a run from before the column, which counts as one that started with the tag.
    seen_not_for_human: bool,
}

impl AppState {
    /// The unfinished runs without the waiting Plants, whose work item is checked at their start.
    pub fn begun_runs(&self, project_id: i64) -> Vec<Begun> {
        let begun = format!(
            "SELECT id, work_item, stage = 'triage', seen_not_for_human IS TRUE FROM runs
             WHERE project_id = ?1 AND state NOT IN ('stopped', 'finished') AND {OF_ITS_TRACKER}
                AND EXISTS (SELECT 1 FROM agents a WHERE a.run_id = runs.id)"
        );
        self.rows(&begun, [project_id], |r| {
            Ok(Begun {
                run: r.get(0)?,
                number: r.get(1)?,
                triages: r.get(2)?,
                seen_not_for_human: r.get(3)?,
            })
        })
    }

    fn see_not_for_human(&self, run: i64) {
        let see = "UPDATE runs SET seen_not_for_human = 1 WHERE id = ?1";
        if let Err(e) = self.db.lock().unwrap().execute(see, [run]) {
            eprintln!("could not store that run {run} has no {READY_FOR_HUMAN}: {e}");
        }
    }

    pub(super) fn end_outside(self: &Arc<Self>, run: &Run, edit: &Edit) -> rusqlite::Result<()> {
        let body = format!(
            "The work item changed in the tracker, so the factory stopped its run. {}",
            edit.what
        );
        if edit.is_over && run.stage != Stage::Triage && run.worktree.exists() {
            // For the teardown Notice, which is the only one of such a run.
            let store = "UPDATE runs SET stopped_by = ?1 WHERE id = ?2";
            self.db.lock().unwrap().execute(store, (body, run.id))?;
            return self.end_run(run, "stopped", None);
        }
        self.end_run(run, "stopped", Some((STOPPED_OUTSIDE, &body)))
    }

    pub fn check_not_others(&self, project_id: i64, number: i64) -> Result<(), Failure> {
        if poll::owner(self, project_id, number) == Some(Owner::Other) {
            let message = format!("#{number} is assigned to someone else");
            return Err(refuse(StatusCode::CONFLICT, message));
        }
        Ok(())
    }
}

/// Runs after each poll. `begun` is from before it, so what it read is newer than their start.
pub async fn stop_edited(state: &Arc<AppState>, id: i64, begun: Vec<Begun>) {
    let numbers = begun.iter().map(|b| b.number).collect();
    let Some((tracker, items)) = poll::latest(state, id, &numbers) else {
        return;
    };
    for Begun {
        run,
        number,
        triages,
        mut seen_not_for_human,
    } in begun
    {
        let mut edit_of = |item: &WorkItem| {
            if !seen_not_for_human && !item.has_label(READY_FOR_HUMAN) {
                state.see_not_for_human(run);
                seen_not_for_human = true;
            }
            item.edit_that_ends_a_run(triages, !seen_not_for_human)
        };
        if items.get(&number).is_some_and(|i| edit_of(i).is_none()) {
            continue;
        }
        // Read on its own: the poll can be behind the tracker, and it lists no Hidden work item.
        let edit = match tracker.read_any(number).await {
            Ok(Some(item)) => edit_of(&item),
            Ok(None) => Some(Edit {
                what: "It is gone from the tracker.".into(),
                is_over: true,
            }),
            Err(e) => {
                eprintln!("could not read #{number}, so its run goes on: {e}");
                None
            }
        };
        // A run that is just ending or going on is refused, and the next poll finds it again. One that
        // the dev stopped since can have a teardown now, which `end_early` would cut off.
        if let Some(edit) = edit
            && state.unfinished_runs(id).contains_key(&number)
            && let Err((_, Json(e))) = end_early(state.clone(), run, Stop::Outside(edit)).await
        {
            eprintln!("could not stop run {run}: {e}");
        }
    }
}
