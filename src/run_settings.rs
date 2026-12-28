//! What the dev sets for a run, and the factory-wide defaults that fill it in.

use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::projects::{AppState, Failure, Settings, bad_request};
use crate::runs::not_stored;
use crate::stages::Stage;

pub const TABLE: &str = "
    CREATE TABLE IF NOT EXISTS run_defaults (
        id INTEGER PRIMARY KEY CHECK (id = 1),
        settings TEXT NOT NULL
    );";

/// Each name is the CLI's own alias for the latest model of that tier.
#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    Fable,
    Opus,
    Sonnet,
    Haiku,
}

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::Fable => "fable",
            Model::Opus => "opus",
            Model::Sonnet => "sonnet",
            Model::Haiku => "haiku",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

impl Effort {
    pub fn name(self) -> &'static str {
        match self {
            Effort::Low => "low",
            Effort::Medium => "medium",
            Effort::High => "high",
            Effort::Xhigh => "xhigh",
            Effort::Max => "max",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy)]
pub struct Group {
    pub model: Model,
    /// `None` leaves it to the CLI.
    pub effort: Option<Effort>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct RunDefaults {
    reviewer_count: u8,
    browser_checks: bool,
    judging: Group,
    doing: Group,
}

impl Default for RunDefaults {
    fn default() -> RunDefaults {
        let group = |model| Group {
            model,
            effort: None,
        };
        RunDefaults {
            reviewer_count: 3,
            browser_checks: false,
            judging: group(Model::Opus),
            doing: group(Model::Sonnet),
        }
    }
}

impl RunDefaults {
    fn check(&self) -> Result<(), Failure> {
        if self.reviewer_count > 5 {
            return Err(bad_request("The reviewer count goes from 0 to 5"));
        }
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct RunSettings {
    #[serde(flatten)]
    chosen: RunDefaults,
    pub instruction_files: Vec<String>,
    /// Of the project's list. `None` is the root of the worktree, for a project without one.
    #[serde(default)]
    pub start_directory: Option<String>,
    #[serde(default)]
    pub added_directories: Vec<String>,
}

impl RunSettings {
    /// `None` is a run from before there were run settings.
    pub fn stored(json: Option<String>) -> RunSettings {
        json.and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub fn check(&self, project: &Settings) -> Result<(), Failure> {
        self.chosen.check()?;
        if self.chosen.browser_checks && project.browser_skill.is_none() {
            return Err(bad_request("Browser checks need a project browser skill"));
        }
        let offered = &project.instruction_files;
        match self.instruction_files.iter().find(|f| !offered.contains(f)) {
            Some(file) => Err(bad_request(format!(
                "{file} is not an instruction file of this project"
            ))),
            None => Ok(()),
        }
    }

    /// Only at the Plant: a run that waited starts with what the dev chose, whatever the list is by then.
    pub fn check_directories(&self, project: &Settings) -> Result<(), Failure> {
        let offered = &project.working_directories;
        let mut chosen = self.start_directory.iter().chain(&self.added_directories);
        if let Some(folder) = chosen.find(|folder| !offered.contains(folder)) {
            return Err(bad_request(format!(
                "{folder} is not a working directory of this project"
            )));
        }
        match &self.start_directory {
            None if !offered.is_empty() => Err(bad_request(
                "Choose where the agents start, because this project has working directories",
            )),
            Some(start) if self.added_directories.contains(start) => Err(bad_request(format!(
                "The agents start in {start}, so it cannot be added too"
            ))),
            _ => Ok(()),
        }
    }

    pub fn reviewer_count(&self) -> usize {
        self.chosen.reviewer_count.into()
    }

    pub fn browser_checks(&self) -> bool {
        self.chosen.browser_checks
    }

    pub fn group_of(&self, stage: Stage) -> Group {
        if stage.judges() {
            self.chosen.judging
        } else {
            self.chosen.doing
        }
    }
}

impl AppState {
    pub fn run_defaults(&self) -> RunDefaults {
        self.rows("SELECT settings FROM run_defaults", [], |r| {
            r.get::<_, String>(0)
        })
        .first()
        .and_then(|json| serde_json::from_str(json).ok())
        .unwrap_or_default()
    }
}

pub async fn save_defaults(
    State(state): State<Arc<AppState>>,
    Json(defaults): Json<RunDefaults>,
) -> Result<Json<Value>, Failure> {
    defaults.check()?;
    let sql = "INSERT OR REPLACE INTO run_defaults (id, settings) VALUES (1, ?1)";
    let stored = json!(defaults).to_string();
    let saved = state.db.lock().unwrap().execute(sql, [stored]);
    saved.map_err(not_stored)?;
    let _ = state.changes.send(());
    Ok(Json(json!({})))
}
