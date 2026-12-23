//! What the dev tells the agent of a run without being asked. Every message is stored until an
//! agent has it, so the one that a live agent never got to goes into the next prompt.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::projects::{AppState, Failure, bad_request, refuse};
use crate::runs::{new_uuid, not_stored};

// `message` is the uuid of the line that took the text to a live agent. It is null once the agent
// has the text, from that line or in its prompt. The row goes when that agent also begins to work.
pub const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS feedback (
        id INTEGER PRIMARY KEY,
        run_id INTEGER NOT NULL,
        text TEXT NOT NULL,
        message TEXT
    );";

/// For the stdin of a live agent.
pub struct Message {
    pub text: String,
    pub uuid: String,
    pub now: bool,
}

impl Message {
    pub fn line(&self) -> Value {
        let mut line = json!({"type": "user", "parent_tool_use_id": null,
            "message": {"role": "user", "content": self.text},
            "uuid": self.uuid, "origin": {"kind": "human"}});
        if self.now {
            line["priority"] = "now".into();
        }
        line
    }
}

impl AppState {
    /// Everything no agent has read, for the prompt of the run's next agent. From here on the
    /// receiver gets what the dev sends.
    pub fn listen_for_feedback(
        &self,
        run: i64,
    ) -> rusqlite::Result<(Vec<String>, mpsc::UnboundedReceiver<Message>)> {
        let (sender, receiver) = mpsc::unbounded_channel();
        // Held to the end, so no message lands both in the prompt and on stdin.
        let mut listeners = self.listeners.lock().unwrap();
        let sql = "UPDATE feedback SET message = NULL WHERE run_id = ?1";
        self.db.lock().unwrap().execute(sql, [run])?;
        let queued = self.rows(
            "SELECT text FROM feedback WHERE run_id = ?1 ORDER BY id",
            [run],
            |r| r.get(0),
        );
        listeners.insert(run, sender);
        Ok((queued, receiver))
    }

    pub fn feedback_arrived(&self, message: &str) -> rusqlite::Result<()> {
        let sql = "UPDATE feedback SET message = NULL WHERE message = ?1";
        self.db.lock().unwrap().execute(sql, [message])?;
        Ok(())
    }

    /// Call it only once the run's agent has begun: one that is paused before that gets the whole
    /// prompt again in a new session.
    pub fn drop_read_feedback(&self, run: i64) -> rusqlite::Result<()> {
        let sql = "DELETE FROM feedback WHERE run_id = ?1 AND message IS NULL";
        if self.db.lock().unwrap().execute(sql, [run])? > 0 {
            let _ = self.changes.send(());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct Feedback {
    text: String,
    /// Interrupt now, not send. It makes no difference while no agent is live.
    now: bool,
}

pub async fn send(
    State(state): State<Arc<AppState>>,
    UrlPath(run): UrlPath<i64>,
    Json(Feedback { text, now }): Json<Feedback>,
) -> Result<Json<Value>, Failure> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err(bad_request("The feedback is empty"));
    }
    let listeners = state.listeners.lock().unwrap();
    let db = state.db.lock().unwrap();
    let uuid = new_uuid(&db).map_err(not_stored)?;
    let stored = db
        .execute(
            "INSERT INTO feedback (run_id, text, message)
             SELECT id, ?2, ?3 FROM runs WHERE id = ?1 AND state NOT IN ('stopped', 'finished')",
            params![run, text, uuid],
        )
        .map_err(not_stored)?;
    if stored == 0 {
        let message = "This run has ended, so no agent will read the feedback";
        return Err(refuse(StatusCode::CONFLICT, message));
    }
    if let Some(listener) = listeners.get(&run) {
        // The agent may be ending. The stored text then waits for the next one.
        let _ = listener.send(Message { text, uuid, now });
    }
    let _ = state.changes.send(());
    Ok(Json(json!({})))
}
