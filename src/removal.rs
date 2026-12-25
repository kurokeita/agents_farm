//! The end of a project: its rows, its run folders and its polls. Nothing here calls the tracker or git.

use std::io::ErrorKind;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::projects::{AppState, Failure, refuse};
use crate::runs::not_stored;
use crate::transcript::AgentFiles;

/// The rows that name a run go before the runs.
const DELETE: [&str; 7] = [
    "DELETE FROM agents WHERE run_id IN (SELECT id FROM runs WHERE project_id = ?1)",
    "DELETE FROM feedback WHERE run_id IN (SELECT id FROM runs WHERE project_id = ?1)",
    "DELETE FROM runs WHERE project_id = ?1",
    "DELETE FROM inbox WHERE project_id = ?1",
    "DELETE FROM merges WHERE project_id = ?1",
    "DELETE FROM plots WHERE project_id = ?1",
    "DELETE FROM projects WHERE id = ?1",
];

fn being_removed() -> Failure {
    refuse(StatusCode::CONFLICT, "This project is being removed")
}

impl AppState {
    /// For a command that holds the lock of what it reserves: `remove` marks the project first and
    /// looks at the reservations after that, so one of the two always sees the other.
    pub fn check_not_removing(&self, project: i64) -> Result<(), Failure> {
        if self.removing.lock().unwrap().contains(&project) {
            return Err(being_removed());
        }
        Ok(())
    }

    pub fn removal_blockers(&self, id: i64) -> Vec<String> {
        let of_project = |of: &&(i64, i64)| of.0 == id;
        // Before the runs: a start stores its run before it leaves `planting`.
        let planting = self.planting.lock().unwrap().clone();
        let starting = planting.keys().filter(of_project);
        let mut blockers: Vec<String> = starting
            .map(|(_, number)| format!("a run on #{number} is starting"))
            .collect();
        let moving = self.moving.lock().unwrap().clone();
        let moving = moving.keys().filter(of_project);
        blockers.extend(moving.map(|(_, number)| format!("#{number} is being moved")));
        let chores = self.chores.lock().unwrap().clone();
        let chores = chores.iter().filter(|(of, _)| of.0 == id);
        blockers.extend(chores.map(|((_, number), chore)| {
            format!("the worktree of #{number} is being {}", chore.doing())
        }));
        blockers.extend(self.rows(
            "SELECT r.work_item, NULLIF(r.tracker_url, p.tracker_url)
             FROM runs r JOIN projects p ON p.id = r.project_id
             WHERE p.id = ?1 AND r.state NOT IN ('stopped', 'finished') ORDER BY r.work_item",
            [id],
            |r| {
                let (number, earlier): (i64, Option<String>) = (r.get(0)?, r.get(1)?);
                let under = earlier.map(|url| format!(" under {url}"));
                let under = under.unwrap_or_default();
                Ok(format!("#{number} has an unfinished run{under}"))
            },
        ));
        blockers.extend(self.worktree_folders(id));
        blockers
    }

    /// From the folders alone, so one of an earlier Tracker URL or of a triage counts too.
    fn worktree_folders(&self, id: i64) -> Vec<String> {
        let folders = std::fs::read_dir(self.data_dir.join("worktrees"));
        let mut found: Vec<String> = folders
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|folder| {
                let name = folder.file_name().into_string().ok()?;
                let is_ours = ["work", "triage"].map(|kind| format!("{kind}-{id}-"));
                let is_ours = is_ours.iter().any(|start| name.starts_with(start));
                let number = name.rsplit('-').next().filter(|_| is_ours)?;
                let path = folder.path();
                Some(format!(
                    "#{number} still has a worktree in {}",
                    path.display()
                ))
            })
            .collect();
        found.sort();
        found
    }

    /// The folders go first: a row that is gone could no longer name one that is left behind.
    fn delete_project(&self, id: i64) -> Result<(), Failure> {
        for (run, agent) in self.agents_of(id, None) {
            let folder = AgentFiles::of(self, run, agent).folder;
            if let Err(e) = std::fs::remove_dir_all(&folder)
                && e.kind() != ErrorKind::NotFound
            {
                let message = format!(
                    "Could not delete {}: {e}. The project stays. Remove it again once the folder can go",
                    folder.display()
                );
                return Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, message));
            }
        }
        // Held over the rows, so a poll that returns now finds the project whole or gone.
        let mut polls = self.polls.lock().unwrap();
        let deleted = || {
            let mut db = self.db.lock().unwrap();
            let tx = db.transaction()?;
            for delete in DELETE {
                tx.execute(delete, [id])?;
            }
            tx.commit()
        };
        deleted().map_err(not_stored)?;
        polls.remove(&id);
        if let Some(repoll) = self.repoll.lock().unwrap().remove(&id) {
            repoll.notify_one();
        }
        Ok(())
    }
}

pub async fn remove(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    if state.project(id).is_none() {
        return Err(refuse(StatusCode::NOT_FOUND, "no such project"));
    }
    if !state.removing.lock().unwrap().insert(id) {
        return Err(being_removed());
    }
    let blockers = state.removal_blockers(id);
    if !blockers.is_empty() {
        state.removing.lock().unwrap().remove(&id);
        let message = format!(
            "This project cannot be removed yet: {}",
            blockers.join("; ")
        );
        return Err(refuse(StatusCode::CONFLICT, message));
    }
    // It runs to its end even when the browser tab that asked for it is closed.
    let removal = tokio::task::spawn_blocking(move || {
        let removed = state.delete_project(id);
        // A removed project keeps its mark: a command that had already read it must not bring it back.
        if removed.is_err() {
            state.removing.lock().unwrap().remove(&id);
        }
        let _ = state.changes.send(());
        removed
    });
    removal
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))
        .map(|()| Json(json!({})))
}
