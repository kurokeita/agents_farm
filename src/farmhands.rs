//! The farmhands of the factory: how many there are, who has one and who waits for one. Every agent
//! gets its farmhand from `deal`.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::projects::{AppState, Failure, bad_request};
use crate::runs::not_stored;

const DEFAULT_LIMIT: i64 = 12;

pub const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS farmhand_limit (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        farmhands INTEGER NOT NULL
    );";

#[derive(Clone, Copy)]
pub struct Request {
    /// The project and the work item.
    pub of: (i64, i64),
    /// For the next agent of a run that has already started, which goes ahead of every other request.
    pub started: bool,
    /// From the seed bag, so the farmhand fetches the seed first.
    pub planted: bool,
}

struct Waiter {
    request: Request,
    place: oneshot::Sender<Farmhand>,
}

/// In memory only. The runs that wait are stored too, with the time of their request.
#[derive(Default)]
pub struct Line {
    /// The oldest first.
    waiting: Vec<Waiter>,
    /// The number of each `Farmhand` there is.
    lent: Vec<(i64, Request)>,
    /// The last one got free last.
    freed: Vec<i64>,
}

/// Counts as busy until it is dropped, and after that for as long as a stored agent has its number.
pub struct Farmhand {
    state: Arc<AppState>,
    pub number: i64,
}

impl Drop for Farmhand {
    fn drop(&mut self) {
        let is_other = |(number, _): &(i64, Request)| *number != self.number;
        self.state.line.lock().unwrap().lent.retain(is_other);
        self.state.free([self.number]);
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BusyFarmhand {
    farmhand: i64,
    project: i64,
    work_item: i64,
    waiting_on_dev: bool,
    planted: bool,
}

/// `None` while the limit or more are busy.
fn next_farmhand(busy: &[i64], freed: &[i64], limit: i64) -> Option<i64> {
    if busy.len() as i64 >= limit {
        return None;
    }
    let last_freed_first = freed.iter().rev().copied();
    last_freed_first
        .chain(0..limit)
        .find(|number| *number < limit && !busy.contains(number))
}

/// The farmhands that the run's agents have by now, the first one first.
pub fn held_by(db: &Connection, run: i64) -> rusqlite::Result<Vec<i64>> {
    let held = "SELECT farmhand FROM agents
         WHERE run_id = ?1 AND farmhand IS NOT NULL GROUP BY farmhand ORDER BY MIN(id)";
    db.prepare(held)?.query_map([run], |r| r.get(0))?.collect()
}

impl AppState {
    pub fn farmhand_limit(&self) -> i64 {
        let stored = self.rows("SELECT farmhands FROM farmhand_limit", [], |r| r.get(0));
        let limit = stored.first().copied().unwrap_or(DEFAULT_LIMIT);
        limit.min(self.max_farmhands)
    }

    pub fn busy_farmhands(&self) -> Vec<BusyFarmhand> {
        self.busy_with(&self.line.lock().unwrap())
    }

    fn busy_with(&self, line: &Line) -> Vec<BusyFarmhand> {
        // Only the run's first farmhand fetches the seed. The other reviewers walk straight in.
        let mut busy = self.rows(
            "SELECT DISTINCT a.farmhand, r.project_id, r.work_item,
                EXISTS (SELECT 1 FROM inbox i JOIN agents q ON q.id = i.agent_id
                    WHERE q.run_id = r.id AND q.farmhand = a.farmhand),
                COALESCE(r.planted, 1) AND a.farmhand IS
                    (SELECT f.farmhand FROM agents f WHERE f.run_id = r.id ORDER BY f.id LIMIT 1)
             FROM agents a JOIN runs r ON r.id = a.run_id
             WHERE r.state NOT IN ('stopped', 'finished') AND a.farmhand IS NOT NULL",
            [],
            |r| {
                Ok(BusyFarmhand {
                    farmhand: r.get(0)?,
                    project: r.get(1)?,
                    work_item: r.get(2)?,
                    waiting_on_dev: r.get(3)?,
                    planted: r.get(4)?,
                })
            },
        );
        let asking = "SELECT project_id, work_item FROM inbox WHERE kind = 'question'";
        let asking: Vec<(i64, i64)> = self.rows(asking, [], |r| Ok((r.get(0)?, r.get(1)?)));
        for &(farmhand, Request { of, planted, .. }) in &line.lent {
            if busy.iter().all(|b| b.farmhand != farmhand) {
                busy.push(BusyFarmhand {
                    farmhand,
                    project: of.0,
                    work_item: of.1,
                    waiting_on_dev: asking.contains(&of),
                    planted,
                });
            }
        }
        busy
    }

    /// Whether a lower limit was set while more farmhands were at work.
    pub fn is_over_the_limit(&self) -> bool {
        self.busy_farmhands().len() as i64 > self.farmhand_limit()
    }

    /// The farmhand is there at once when one is free and nobody is ahead. A receiver that is dropped
    /// leaves the line, or gives the farmhand back.
    pub fn ask_for_farmhand(self: &Arc<Self>, request: Request) -> oneshot::Receiver<Farmhand> {
        let (place, farmhand) = oneshot::channel();
        let waiter = Waiter { request, place };
        self.line.lock().unwrap().waiting.push(waiter);
        self.deal();
        farmhand
    }

    pub fn leave_line(&self, of: (i64, i64)) {
        let mut line = self.line.lock().unwrap();
        line.waiting.retain(|waiter| waiter.request.of != of);
    }

    /// The work items of the project that wait for a farmhand.
    pub fn numbers_in_line(&self, project: i64) -> BTreeSet<i64> {
        let line = self.line.lock().unwrap();
        let waiting = line.waiting.iter().filter(|w| !w.place.is_closed());
        let of_project = waiting.filter(|w| w.request.of.0 == project);
        of_project.map(|w| w.request.of.1).collect()
    }

    /// For numbers that no stored agent has any more.
    pub fn free(self: &Arc<Self>, farmhands: impl IntoIterator<Item = i64>) {
        self.line.lock().unwrap().freed.extend(farmhands);
        self.deal();
    }

    /// Hands out every farmhand that is free. Holds the line throughout one deal, so two of them
    /// never give away the same farmhand. Never call it with `line` or `db` locked.
    fn deal(self: &Arc<Self>) {
        loop {
            // It goes back only once the line is unlocked, which its drop needs.
            let _refused = {
                let mut line = self.line.lock().unwrap();
                line.waiting.retain(|waiter| !waiter.place.is_closed());
                if line.waiting.is_empty() {
                    return;
                }
                let busy: Vec<_> = self.busy_with(&line).iter().map(|b| b.farmhand).collect();
                let Some(number) = next_farmhand(&busy, &line.freed, self.farmhand_limit()) else {
                    return;
                };
                let started = line.waiting.iter().position(|w| w.request.started);
                let Waiter { request, place } = line.waiting.remove(started.unwrap_or(0));
                line.freed.retain(|freed| *freed != number);
                line.lent.push((number, request));
                let state = self.clone();
                place.send(Farmhand { state, number }).err()
            };
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Limit {
    farmhand_limit: f64,
}

pub async fn save_limit(
    State(state): State<Arc<AppState>>,
    Json(Limit { farmhand_limit }): Json<Limit>,
) -> Result<Json<Value>, Failure> {
    let max = state.max_farmhands;
    let farmhands = farmhand_limit as i64;
    if farmhand_limit.fract() != 0.0 || !(1..=max).contains(&farmhands) {
        let message = format!("The farmhand limit is a whole number from 1 to {max}");
        return Err(bad_request(message));
    }
    let sql = "INSERT OR REPLACE INTO farmhand_limit (id, farmhands) VALUES (1, ?1)";
    let saved = state.db.lock().unwrap().execute(sql, [farmhands]);
    saved.map_err(not_stored)?;
    let _ = state.changes.send(());
    state.deal();
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_farmhand_that_got_free_last_goes_first_and_the_limit_holds() {
        assert_eq!(next_farmhand(&[], &[], 12), Some(0));
        assert_eq!(next_farmhand(&[0, 1, 2], &[], 12), Some(3));
        assert_eq!(next_farmhand(&[0, 1, 2], &[7, 5], 12), Some(5));
        assert_eq!(next_farmhand(&[0, 1, 5], &[7, 5], 12), Some(7));
        assert_eq!(next_farmhand(&[0, 1, 2], &[], 3), None);
    }

    #[test]
    fn a_lower_limit_hands_out_no_number_from_above_it() {
        assert_eq!(next_farmhand(&[7, 0], &[9], 3), Some(1));
        assert_eq!(next_farmhand(&[7, 8, 9], &[], 3), None);
    }
}
