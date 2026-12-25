//! The replies that rework runs propose for the review threads they fixed. Only the dev's Post sends one.

use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{clip, not_stored};
use crate::azure;
use crate::inbox::NOW;
use crate::poll;
use crate::projects::{AppState, Failure, bad_request, refuse};
use crate::stages::Stage;
use crate::tracker_writes::ARE_OFF;

/// How much of a thread's first comment the entry shows, in characters.
const EXCERPT: usize = 300;

/// Runs at the start. Nobody knows how far the post of a factory that ended came, so the entry says so
/// and leaves a second post to the dev.
pub fn doubt_cut_off_posts(db: &Connection) -> rusqlite::Result<()> {
    let doubt = "UPDATE inbox SET posting = 'cut off' WHERE posting = 'under way'";
    db.execute(doubt, []).map(drop)
}

/// A reply of `run` to `thread`, which is as the run was started with it. It takes the place of an
/// unsent one in the same thread.
pub(super) fn propose(
    tx: &Transaction,
    run: i64,
    thread: &Value,
    reply: &str,
) -> rusqlite::Result<()> {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let id = text(&thread["id"]);
    let place = match (thread["file"].as_str(), &thread["line"]) {
        (None, _) => "the pull request".into(),
        (Some(file), Value::Null) => file.into(),
        (Some(file), line) => format!("{file}:{line}"),
    };
    // By its pull request too, since threads of two can have the same id. Not by its own link, which
    // changes when the first comment is deleted.
    let old = "DELETE FROM inbox WHERE thread = ?1 AND run_id IN (
        SELECT old.id FROM runs old JOIN runs new USING (project_id)
        WHERE new.id = ?2 AND old.rework ->> 'pull_request' = new.rework ->> 'pull_request')";
    tx.execute(old, params![id, run])?;
    let insert = format!(
        "INSERT INTO inbox (kind, project_id, work_item, run_id, stage, created_at, title, body,
            thread, url, reply)
         SELECT 'reply', project_id, work_item, id, ?2, {NOW}, ?3, ?4, ?5, ?6, ?7
         FROM runs WHERE id = ?1"
    );
    tx.execute(
        &insert,
        params![
            run,
            Stage::Rework.name(),
            format!("Proposed reply on {place}"),
            excerpt(&text(&thread["comments"][0]["body"])),
            id,
            text(&thread["url"]),
            reply,
        ],
    )?;
    Ok(())
}

fn excerpt(comment: &str) -> String {
    match comment.char_indices().nth(EXCERPT) {
        Some((end, _)) => format!("{}…", &comment[..end]),
        None => comment.into(),
    }
}

struct Posting {
    run: i64,
    thread: String,
    /// What the entry goes back to when nothing was sent.
    before: Option<String>,
}

fn closed() -> Failure {
    let message = "This reply is on its way or closed";
    refuse(StatusCode::CONFLICT, message)
}

impl AppState {
    /// Takes the entry, so a second Post or a Skip finds it taken.
    fn begin_to_post(&self, entry: i64) -> Result<Posting, Failure> {
        let db = self.db.lock().unwrap();
        let open = "SELECT project_id, run_id, thread, posting FROM inbox
            WHERE id = ?1 AND kind = 'reply' AND posting IS NOT 'under way'";
        let open = db.query_row(open, [entry], |r| {
            let posting = Posting {
                run: r.get(1)?,
                thread: r.get(2)?,
                before: r.get(3)?,
            };
            Ok((r.get(0)?, posting))
        });
        let (project, posting): (i64, _) =
            open.optional().map_err(not_stored)?.ok_or_else(closed)?;
        self.check_not_removing(project)?;
        // Stored before the post, since a factory that dies in the middle must not hide that.
        let begin = "UPDATE inbox SET posting = 'under way' WHERE id = ?1";
        db.execute(begin, [entry]).map_err(not_stored)?;
        Ok(posting)
    }

    /// `false` when tracker writes are off.
    async fn send_reply(&self, posting: &Posting, text: &str) -> Result<bool, String> {
        let Posting { run, thread, .. } = posting;
        let run = self.run(*run).ok_or("the run of this reply is gone")?;
        let Some(repo) = azure::Repo::of(&run.project.repo_url) else {
            return poll::reply(thread, text).await;
        };
        let link = run.rework.map(|rework| rework.pull_request);
        let of_the_repo = format!("{}/pullrequest/", repo.url());
        let number = clip::pull_request(&link.unwrap_or_default(), &of_the_repo)?;
        repo.reply(number, thread, text).await
    }
}

#[derive(Deserialize)]
pub struct Reply {
    reply: String,
}

pub async fn post(
    State(state): State<Arc<AppState>>,
    UrlPath(entry): UrlPath<i64>,
    Json(Reply { reply }): Json<Reply>,
) -> Result<Json<Value>, Failure> {
    if reply.trim().is_empty() {
        return Err(bad_request("The reply is empty"));
    }
    let posting = state.begin_to_post(entry)?;
    // A task of its own: a closed browser tab must not leave the entry on its way for good.
    let posted = tokio::spawn(async move {
        let sent = state.send_reply(&posting, &reply).await;
        let stored = {
            let db = state.db.lock().unwrap();
            let back = "UPDATE inbox SET posting = ?1 WHERE id = ?2";
            match sent {
                Ok(true) => db.execute("DELETE FROM inbox WHERE id = ?1", [entry]),
                Ok(false) => db.execute(back, params![posting.before, entry]),
                // The tracker can have taken the reply before the error, such as a lost connection.
                Err(_) => db.execute(back, params!["cut off", entry]),
            }
        };
        let _ = state.changes.send(());
        match sent {
            Ok(true) => stored.map(|_| Json(json!({}))).map_err(not_stored),
            Ok(false) => Err(refuse(StatusCode::CONFLICT, ARE_OFF)),
            Err(e) => Err(refuse(StatusCode::BAD_GATEWAY, e)),
        }
    });
    posted
        .await
        .unwrap_or_else(|e| Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())))
}

pub async fn skip(
    State(state): State<Arc<AppState>>,
    UrlPath(entry): UrlPath<i64>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    let skip = "DELETE FROM inbox WHERE id = ?1 AND kind = 'reply' AND posting IS NOT 'under way'";
    let skipped = state.db.lock().unwrap().execute(skip, [entry]);
    if skipped.map_err(not_stored)? == 0 {
        return Err(closed());
    }
    let _ = state.changes.send(());
    Ok(Json(json!({})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_comment_is_cut_between_two_characters() {
        let long = "\u{e6}".repeat(EXCERPT);
        assert_eq!(excerpt(&long), long);
        assert_eq!(excerpt(&format!("{long}b")), format!("{long}…"));
    }
}
