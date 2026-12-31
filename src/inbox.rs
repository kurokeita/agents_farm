use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::oneshot;

use crate::projects::{AppState, Failure, bad_request, refuse};
use crate::runs::not_stored;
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
        request_id TEXT,
        reason TEXT,
        thread TEXT,
        url TEXT,
        reply TEXT,
        posting TEXT
    );";

pub const NOW: &str = "CAST(unixepoch('subsec') * 1000 AS INTEGER)";

const LOGGED_OUT: &str = "`gh` is not logged in to GitHub, so this project's data is stale. Run \
    `gh auth login` in a terminal. This notice closes on the next good poll.";

/// `az` reports an unknown organization with the same text as a missing login.
const AZURE_LOGGED_OUT: &str = "`az` has no working login for this project's Azure DevOps \
    organization, so its data is stale. Run `az login` or `az devops login` in a terminal, and \
    check the organization in the Tracker URL. This notice closes on the next good poll.";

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
    #[serde(flatten)]
    kind_fields: KindFields,
}

#[derive(Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum KindFields {
    Question {
        options: Value,
        multi_select: bool,
    },
    Notice {
        reason: String,
        actions: &'static [&'static str],
    },
    Reply {
        /// Of the review thread, whose first comment is the `body`.
        url: String,
        reply: String,
        /// A post failed or the factory ended during it, so the thread can have it already.
        may_be_posted: bool,
    },
}

pub const RUN_FINISHED: &str = "run finished";
pub const SETUP_FAILED: &str = "setup failed";
pub const STOPPED_OUTSIDE: &str = "stopped outside";
pub const INTERRUPTED: &str = "interrupted by a restart";
const TEARDOWN_DUE: &str = "teardown due";
const PORT_IN_USE: &str = "port in use";
const NOT_STARTED: &str = "not started";
const CLIP_FAILED: &str = "clip failed";
const BRANCH_LEFT: &str = "branch left";
const DISMISSIBLE: [&str; 7] = [
    RUN_FINISHED,
    SETUP_FAILED,
    PORT_IN_USE,
    BRANCH_LEFT,
    NOT_STARTED,
    CLIP_FAILED,
    STOPPED_OUTSIDE,
];

/// The commands a Notice offers as buttons, or `dismiss` when it just informs. `continues` is before a
/// stage that never began.
fn actions(reason: &str, continues: bool) -> &'static [&'static str] {
    match reason {
        INTERRUPTED if continues => &["continue", "stop"],
        "failed" | "blocked" | "missing skill" | INTERRUPTED => &["retry", "stop"],
        _ if DISMISSIBLE.contains(&reason) => &["dismiss"],
        TEARDOWN_DUE => &["teardown"],
        _ => &[],
    }
}

/// Raises a Notice about a run that cannot go on or that finished, or about its worktree.
pub fn insert_notice(
    db: &Connection,
    from: &Asker,
    reason: &str,
    body: &str,
) -> rusqlite::Result<()> {
    let title = match reason {
        RUN_FINISHED => "Run finished".into(),
        SETUP_FAILED => "Worktree setup failed".into(),
        STOPPED_OUTSIDE => "Run stopped".into(),
        _ => format!("Run paused: {} {reason}", from.stage),
    };
    db.execute(
        &format!(
            "INSERT INTO inbox (kind, project_id, work_item, run_id, stage, agent_id,
                created_at, title, body, reason)
             VALUES ('notice', ?1, ?2, ?3, ?4, ?5, {NOW}, ?6, ?7, ?8)"
        ),
        params![
            from.project,
            from.work_item,
            from.run,
            from.stage,
            from.agent,
            title,
            body,
            reason,
        ],
    )?;
    Ok(())
}

pub fn delete_notices_of(db: &Connection, run: i64) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM inbox WHERE kind = 'notice' AND run_id = ?1",
        [run],
    )?;
    Ok(())
}

/// Takes the place of the one before, so a work item never has two.
pub fn set_teardown_notice(
    db: &mut Connection,
    project: i64,
    work_item: i64,
    body: &str,
) -> rusqlite::Result<()> {
    let tx = db.transaction()?;
    close_teardown_notice(&tx, project, work_item, "")?;
    let title = "Worktree teardown due";
    insert_without_run(&tx, project, work_item, title, body, TEARDOWN_DUE)?;
    tx.commit()
}

pub fn insert_port_notice(
    db: &Connection,
    project: i64,
    work_item: i64,
    body: &str,
) -> rusqlite::Result<()> {
    let title = "Port still in use";
    insert_without_run(db, project, work_item, title, body, PORT_IN_USE)
}

pub fn insert_branch_notice(
    db: &Connection,
    project: i64,
    work_item: i64,
    body: &str,
) -> rusqlite::Result<()> {
    let title = "Local branch left behind";
    insert_without_run(db, project, work_item, title, body, BRANCH_LEFT)
}

pub fn insert_not_started_notice(
    db: &Connection,
    project: i64,
    work_item: i64,
    body: &str,
) -> rusqlite::Result<()> {
    let title = "Run not started";
    insert_without_run(db, project, work_item, title, body, NOT_STARTED)
}

/// It names no run, so a later stage of the run does not close it.
pub fn insert_clip_notice(
    db: &Connection,
    project: i64,
    work_item: i64,
    body: &str,
) -> rusqlite::Result<()> {
    let title = "Clip failed";
    insert_without_run(db, project, work_item, title, body, CLIP_FAILED)
}

fn insert_without_run(
    db: &Connection,
    project: i64,
    work_item: i64,
    title: &str,
    body: &str,
    reason: &str,
) -> rusqlite::Result<()> {
    // The end of a teardown can come after the project was removed.
    let insert = format!(
        "INSERT INTO inbox (kind, project_id, work_item, created_at, title, body, reason)
         SELECT 'notice', ?1, ?2, {NOW}, ?3, ?4, ?5
         WHERE EXISTS (SELECT 1 FROM projects WHERE id = ?1)"
    );
    db.execute(&insert, params![project, work_item, title, body, reason])?;
    Ok(())
}

/// Only when its body ends with `ending`. An empty one closes any.
pub fn close_teardown_notice(
    db: &Connection,
    project: i64,
    work_item: i64,
    ending: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM inbox WHERE project_id = ?1 AND work_item = ?2 AND reason = ?3
             AND body LIKE '%' || ?4",
        params![project, work_item, TEARDOWN_DUE, ending],
    )?;
    Ok(())
}

impl AppState {
    /// The work items that have one.
    pub fn teardown_notices(&self, project: i64) -> BTreeSet<i64> {
        let sql = "SELECT work_item FROM inbox WHERE project_id = ?1 AND reason = ?2";
        let numbers = self.rows(sql, params![project, TEARDOWN_DUE], |r| r.get(0));
        numbers.into_iter().collect()
    }

    pub fn inbox(&self) -> Vec<Entry> {
        self.rows(
            "SELECT id, kind, project_id, work_item, run_id, stage, agent_id, created_at,
                    title, body, options, multi_select, reason,
                    EXISTS (SELECT 1 FROM agents a WHERE a.id = agent_id
                        AND a.unread_prompt IS NOT NULL AND a.interrupted IS NULL),
                    url, reply, posting IS 'cut off'
             FROM inbox ORDER BY id",
            [],
            |r| {
                let kind: String = r.get(1)?;
                let kind_fields = match &*kind {
                    "reply" => KindFields::Reply {
                        url: r.get(14)?,
                        reply: r.get(15)?,
                        may_be_posted: r.get(16)?,
                    },
                    "notice" => {
                        let reason: String = r.get(12)?;
                        KindFields::Notice {
                            actions: actions(&reason, r.get(13)?),
                            reason,
                        }
                    }
                    _ => KindFields::Question {
                        options: serde_json::from_str(&r.get::<_, String>(10)?).unwrap_or_default(),
                        multi_select: r.get(11)?,
                    },
                };
                Ok(Entry {
                    id: r.get(0)?,
                    kind,
                    project: r.get(2)?,
                    work_item: r.get(3)?,
                    run: r.get(4)?,
                    stage: r.get(5)?,
                    agent: r.get(6)?,
                    created_at: r.get(7)?,
                    title: r.get(8)?,
                    body: r.get(9)?,
                    kind_fields,
                })
            },
        )
    }

    /// Keeps the one Notice about a project's polls true: `None` is a good poll, which closes it.
    pub fn report_poll(&self, project: i64, error: Option<&str>) -> rusqlite::Result<()> {
        const OF_PROJECT: &str = "kind = 'notice' AND project_id = ?1 AND work_item IS NULL";
        let db = self.db.lock().unwrap();
        let Some(error) = error else {
            let closed = db.execute(&format!("DELETE FROM inbox WHERE {OF_PROJECT}"), [project])?;
            if closed > 0 {
                let _ = self.changes.send(());
            }
            return Ok(());
        };
        const AZURE_SIGNS: &[&str] = &[
            "az login",
            "az devops login",
            "TF400813",
            "requires user authentication",
        ];
        let has = |signs: &[&str]| signs.iter().any(|sign| error.contains(sign));
        let (reason, title, body) = if has(&["HTTP 401", "gh auth login"]) {
            ("auth failed", "Tracker login failed", LOGGED_OUT)
        } else if has(AZURE_SIGNS) {
            ("auth failed", "Tracker login failed", AZURE_LOGGED_OUT)
        } else {
            ("poll failed", "Tracker poll failed", error)
        };
        let same: Option<bool> = db
            .query_row(
                &format!("SELECT reason = ?2 AND body = ?3 FROM inbox WHERE {OF_PROJECT}"),
                params![project, reason, body],
                |r| r.get(0),
            )
            .optional()?;
        let sql = match same {
            Some(true) => return Ok(()),
            Some(false) => {
                format!("UPDATE inbox SET reason = ?2, title = ?3, body = ?4 WHERE {OF_PROJECT}")
            }
            None => format!(
                "INSERT INTO inbox (kind, project_id, reason, title, body, created_at)
                 VALUES ('notice', ?1, ?2, ?3, ?4, {NOW})"
            ),
        };
        db.execute(&sql, params![project, reason, title, body])?;
        let _ = self.changes.send(());
        Ok(())
    }

    /// Posts one entry per question. The receiver gets the input with all `answers` once the last
    /// one is in.
    pub fn ask(&self, from: &Asker, asking: Asking) -> rusqlite::Result<oneshot::Receiver<Value>> {
        let mut asked = self.asked.lock().unwrap();
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        for question in &asking.questions {
            tx.execute(
                &format!(
                    "INSERT INTO inbox (kind, project_id, work_item, run_id, stage, agent_id,
                        created_at, title, body, options, multi_select, request_id)
                     VALUES ('question', ?1, ?2, ?3, ?4, ?5, {NOW}, ?6, ?7, ?8, ?9, ?10)"
                ),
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

    /// Nobody waits for these answers any more. An agent that `ended` remembers that it was asking,
    /// so Retry stage can resume its session.
    pub fn close_questions(&self, agent: i64, ended: bool) -> rusqlite::Result<()> {
        let mut asked = self.asked.lock().unwrap();
        asked.retain(|(asker, _), _| *asker != agent);
        let mut db = self.db.lock().unwrap();
        let tx = db.transaction()?;
        let closed = tx.execute(
            "DELETE FROM inbox WHERE kind = 'question' AND agent_id = ?1",
            [agent],
        )?;
        if closed > 0 {
            if ended {
                tx.execute("UPDATE agents SET asking = 1 WHERE id = ?1", [agent])?;
            }
            tx.commit()?;
            let _ = self.changes.send(());
        }
        Ok(())
    }
}

pub async fn dismiss(
    State(state): State<Arc<AppState>>,
    UrlPath(id): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let reasons = DISMISSIBLE.join("', '");
    let delete = format!("DELETE FROM inbox WHERE id = ?1 AND reason IN ('{reasons}')");
    let deleted = state
        .db
        .lock()
        .unwrap()
        .execute(&delete, [id])
        .map_err(not_stored)?;
    if deleted == 0 {
        let message = "This entry cannot be dismissed, or is closed";
        return Err(refuse(StatusCode::CONFLICT, message));
    }
    let _ = state.changes.send(());
    Ok(Json(json!({})))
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
        return Err(bad_request("The answer is empty"));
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
    // An agent that is ending keeps the row: `close_questions` reads from it that it was asking.
    let request = asked
        .get_mut(&key)
        .filter(|asked| !asked.reply.is_closed())
        .ok_or_else(gone)?;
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
