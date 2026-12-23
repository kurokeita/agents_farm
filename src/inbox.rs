use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::projects::{AppState, Failure, refuse};
use crate::stream::Asking;

// AUTOINCREMENT, so an answer sent late never lands on a newer entry that got the same id.
pub const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS inbox (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        kind TEXT NOT NULL,
        project_id INTEGER NOT NULL,
        work_item INTEGER,
        run_id INTEGER,
        stage TEXT,
        agent_id INTEGER,
        created_at INTEGER NOT NULL,
        title TEXT NOT NULL,
        body TEXT NOT NULL,
        options TEXT,
        multi_select INTEGER,
        request_id TEXT
    );";

/// A request whose agent waits. In memory only: it dies with the agent's stdin.
pub struct Asked {
    /// The request's own input, which collects the `answers`.
    input: Value,
    reply: oneshot::Sender<Value>,
}

pub struct Asker<'a> {
    pub project: i64,
    pub work_item: i64,
    pub run: i64,
    pub stage: &'a str,
    pub agent: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    id: i64,
    kind: String,
    project: i64,
    work_item: Option<i64>,
    run: Option<i64>,
    stage: Option<String>,
    agent: Option<i64>,
    created_at: i64,
    title: String,
    body: String,
    options: Value,
    multi_select: bool,
}

impl AppState {
    pub fn inbox(&self) -> Vec<Entry> {
        let db = self.db.lock().unwrap();
        let mut stmt = db
            .prepare(
                "SELECT id, kind, project_id, work_item, run_id, stage, agent_id, created_at,
                        title, body, options, multi_select
                 FROM inbox ORDER BY id",
            )
            .unwrap();
        stmt.query_map([], |r| {
            Ok(Entry {
                id: r.get(0)?,
                kind: r.get(1)?,
                project: r.get(2)?,
                work_item: r.get(3)?,
                run: r.get(4)?,
                stage: r.get(5)?,
                agent: r.get(6)?,
                created_at: r.get(7)?,
                title: r.get(8)?,
                body: r.get(9)?,
                options: serde_json::from_str(&r.get::<_, String>(10)?).unwrap_or_default(),
                multi_select: r.get(11)?,
            })
        })
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    }

    /// Posts one entry per question. The receiver gets the input with all `answers` once the last
    /// one is in.
    pub fn ask(&self, from: &Asker, asking: Asking) -> rusqlite::Result<oneshot::Receiver<Value>> {
        let mut asked = self.asked.lock().unwrap();
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for question in &asking.questions {
            tx.execute(
                "INSERT INTO inbox (kind, project_id, work_item, run_id, stage, agent_id,
                    created_at, title, body, options, multi_select, request_id)
                 VALUES ('question', ?1, ?2, ?3, ?4, ?5,
                    CAST(unixepoch('subsec') * 1000 AS INTEGER), ?6, ?7, ?8, ?9, ?10)",
                params![
                    from.project,
                    from.work_item,
                    from.run,
                    from.stage,
                    from.agent,
                    format!("Question from {} · {}", from.stage, question.header),
                    question.question,
                    json!(question.options).to_string(),
                    question.multi_select,
                    asking.request_id,
                ],
            )?;
        }
        tx.commit()?;
        let (reply, answered) = oneshot::channel();
        let input = asking.input;
        asked.insert((from.agent, asking.request_id), Asked { input, reply });
        let _ = self.changes.send(());
        Ok(answered)
    }

    /// Nobody waits for these answers any more, since the agent has ended.
    pub fn close_questions(&self, agent: i64) -> rusqlite::Result<()> {
        let mut asked = self.asked.lock().unwrap();
        asked.retain(|(asker, _), _| *asker != agent);
        let db = self.db.lock().unwrap();
        let closed = db.execute(
            "DELETE FROM inbox WHERE kind = 'question' AND agent_id = ?1",
            [agent],
        )?;
        if closed > 0 {
            let _ = self.changes.send(());
        }
        Ok(())
    }
}

#[derive(Deserialize)]
pub struct Answer {
    /// The chosen labels, the free text, or both.
    answers: Vec<String>,
}

pub async fn answer(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    Json(Answer { answers }): Json<Answer>,
) -> Result<Json<Value>, Failure> {
    // The Agent SDK docs name this separator for a multi-select answer.
    let answer = answers.join(", ");
    if answer.trim().is_empty() {
        return Err(refuse(StatusCode::BAD_REQUEST, "The answer is empty"));
    }
    let internal =
        |e: rusqlite::Error| refuse(StatusCode::INTERNAL_SERVER_ERROR, format!("not saved: {e}"));
    let gone = || {
        let message = "The agent no longer waits for this answer";
        refuse(StatusCode::CONFLICT, message)
    };
    let mut asked = state.asked.lock().unwrap();
    let db = state.db.lock().unwrap();
    let (agent, request_id, question): (i64, String, String) = db
        .query_row(
            "SELECT agent_id, request_id, body FROM inbox WHERE id = ?1 AND kind = 'question'",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .map_err(|_| refuse(StatusCode::NOT_FOUND, "This question is closed"))?;
    let still_open: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM inbox WHERE agent_id = ?1 AND request_id = ?2 AND id != ?3",
            params![agent, request_id, id],
            |r| r.get(0),
        )
        .map_err(internal)?;
    let key = (agent, request_id);
    let request = asked.get_mut(&key).ok_or_else(gone)?;
    db.execute("DELETE FROM inbox WHERE id = ?1", [id])
        .map_err(internal)?;
    let _ = state.changes.send(());
    request.input["answers"][question] = answer.into();
    if still_open == 0
        && let Some(Asked { input, reply }) = asked.remove(&key)
    {
        reply.send(input).map_err(|_| gone())?;
    }
    Ok(Json(json!({})))
}
