//! What the seed bag and the warehouse leave out. The page does the filtering, the host only stores it.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::projects::{AppState, Failure, refuse};
use crate::runs::not_stored;

pub const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS filters (
        project_id INTEGER NOT NULL,
        panel TEXT NOT NULL,
        filter TEXT NOT NULL,
        PRIMARY KEY (project_id, panel)
    );
    CREATE TABLE IF NOT EXISTS hide_others (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        hidden INTEGER NOT NULL
    );";

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Panel {
    SeedBag,
    Warehouse,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Match {
    Or,
    And,
}

#[derive(Serialize, Deserialize)]
pub struct Filter {
    tags: Vec<String>,
    r#match: Match,
    id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HideOthers {
    hide_others: bool,
}

impl AppState {
    pub fn filters(&self) -> BTreeMap<i64, BTreeMap<String, Value>> {
        let mut filters: BTreeMap<i64, BTreeMap<String, Value>> = BTreeMap::new();
        let rows = self.rows("SELECT project_id, panel, filter FROM filters", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?))
        });
        for (project, panel, filter) in rows {
            if let Ok(filter) = serde_json::from_str(&filter) {
                filters.entry(project).or_default().insert(panel, filter);
            }
        }
        filters
    }

    pub fn hides_others(&self) -> bool {
        self.rows("SELECT hidden FROM hide_others", [], |r| r.get(0))
            .pop()
            .unwrap_or(false)
    }
}

pub async fn save(
    State(state): State<Arc<AppState>>,
    UrlPath((project, panel)): UrlPath<(i64, Panel)>,
    Json(filter): Json<Filter>,
) -> Result<Json<Value>, Failure> {
    if state.project(project).is_none() {
        return Err(refuse(StatusCode::NOT_FOUND, "no such project"));
    }
    let panel = match panel {
        Panel::SeedBag => "seed-bag",
        Panel::Warehouse => "warehouse",
    };
    {
        let db = state.db.lock().unwrap();
        // With the lock held, so no row outlives its project.
        state.check_not_removing(project)?;
        db.execute(
            "INSERT OR REPLACE INTO filters (project_id, panel, filter) VALUES (?1, ?2, ?3)",
            params![project, panel, json!(filter).to_string()],
        )
        .map_err(not_stored)?;
    }
    let _ = state.changes.send(());
    Ok(Json(json!({})))
}

pub async fn save_hide_others(
    State(state): State<Arc<AppState>>,
    Json(HideOthers { hide_others }): Json<HideOthers>,
) -> Result<Json<Value>, Failure> {
    let sql = "INSERT OR REPLACE INTO hide_others (id, hidden) VALUES (1, ?1)";
    let saved = state.db.lock().unwrap().execute(sql, [hide_others]);
    saved.map_err(not_stored)?;
    let _ = state.changes.send(());
    Ok(Json(json!({})))
}
