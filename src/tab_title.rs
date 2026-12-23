use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};

use crate::projects::{AppState, Failure};
use crate::runs::not_stored;

const DEFAULT_PREFIX: &str = "Agents Farm";

pub const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS tab_title_prefix (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        prefix TEXT NOT NULL
    );";

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabTitle {
    tab_title_prefix: String,
}

impl AppState {
    pub fn tab_title_prefix(&self) -> String {
        self.rows("SELECT prefix FROM tab_title_prefix", [], |r| r.get(0))
            .pop()
            .unwrap_or_else(|| DEFAULT_PREFIX.into())
    }
}

pub async fn save_prefix(
    State(state): State<Arc<AppState>>,
    Json(mut title): Json<TabTitle>,
) -> Result<Json<TabTitle>, Failure> {
    let prefix = match title.tab_title_prefix.trim() {
        "" => DEFAULT_PREFIX,
        prefix => prefix,
    };
    title.tab_title_prefix = prefix.into();
    let sql = "INSERT OR REPLACE INTO tab_title_prefix (id, prefix) VALUES (1, ?1)";
    let saved = state
        .db
        .lock()
        .unwrap()
        .execute(sql, [&title.tab_title_prefix]);
    saved.map_err(not_stored)?;
    let _ = state.changes.send(());
    Ok(Json(title))
}
