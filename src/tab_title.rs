use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::projects::{AppState, Failure};
use crate::runs::not_stored;
use crate::settings;

const DEFAULT_PREFIX: &str = "Agents Farm";
const PREFIX: &str = "dev.tab_title_prefix";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabTitle {
    tab_title_prefix: String,
}

impl AppState {
    pub fn tab_title_prefix(&self) -> String {
        settings::get(&self.db.lock().unwrap(), PREFIX).unwrap_or_else(|| DEFAULT_PREFIX.into())
    }
}

pub async fn save_prefix(
    State(state): State<Arc<AppState>>,
    Json(title): Json<TabTitle>,
) -> Result<Json<Value>, Failure> {
    let prefix = match title.tab_title_prefix.trim() {
        "" => DEFAULT_PREFIX,
        prefix => prefix,
    };
    let saved = settings::set(&state.db.lock().unwrap(), PREFIX, prefix);
    saved.map_err(not_stored)?;
    let _ = state.changes.send(());
    Ok(Json(json!({"tabTitlePrefix": prefix})))
}
