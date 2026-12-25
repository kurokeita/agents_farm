use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use axum::Json;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::projects::{AppState, Failure, refuse};
use crate::runs::clip::clips_in;
use crate::stream::{Event, Line, Outcome, parse};

pub struct AgentFiles {
    pub folder: PathBuf,
    pub log: PathBuf,
    /// Written by the host alone when the stage ends, so its presence ends the transcript.
    pub outcome: PathBuf,
    /// Where an agent that may write files puts its outcome, for the host to check.
    pub report: PathBuf,
    /// What a setup script printed. It has no stream, so its log stays empty.
    pub output: PathBuf,
}

impl AgentFiles {
    pub fn of(state: &AppState, run: i64, agent: i64) -> AgentFiles {
        let folder = state.data_dir.join("runs").join(run.to_string());
        AgentFiles {
            log: folder.join(format!("agent-{agent}.jsonl")),
            outcome: folder.join(format!("agent-{agent}.outcome.json")),
            report: folder.join(format!("agent-{agent}.report.json")),
            output: folder.join(format!("agent-{agent}.output.log")),
            folder,
        }
    }

    /// When the stream log last grew, in milliseconds since the Unix epoch.
    pub fn last_event_at(&self) -> std::io::Result<u64> {
        let written = std::fs::metadata(&self.log)?.modified()?;
        let since_epoch = written.duration_since(UNIX_EPOCH).unwrap_or_default();
        Ok(since_epoch.as_millis() as u64)
    }

    /// The events the stream carried, by their line. Tokens of a finished message are left out.
    fn read(&self) -> std::io::Result<(Vec<Value>, u64)> {
        let last_event_at = self.last_event_at()?;
        let mut log = BufReader::new(File::open(&self.log)?);
        let mut events = vec![(0, Event::StageStart)];
        let mut open_message = Vec::new();
        let mut line = Vec::new();
        let mut number: u64 = 0;
        // A last line with no line feed is still being written. The stream will carry it.
        while log.read_until(b'\n', &mut line)? > 0 && line.ends_with(b"\n") {
            number += 1;
            if let Line::Events(parsed) | Line::Read { events: parsed, .. } = parse(&line) {
                for event in parsed {
                    match &event {
                        Event::Text { .. } => {
                            open_message.push((number, event));
                            continue;
                        }
                        Event::Message { role, .. } if role == "assistant" => open_message.clear(),
                        _ => {}
                    }
                    events.push((number, event));
                }
            }
            line.clear();
        }
        events.append(&mut open_message);
        if let Ok(outcome) = std::fs::read(&self.outcome) {
            let outcome: Outcome = serde_json::from_slice(&outcome)?;
            events.push((number + 1, Event::StageEnd { outcome }));
        }
        let events = events
            .into_iter()
            .map(|(line, event)| json!({"line": line, "event": event}))
            .collect();
        Ok((events, last_event_at))
    }
}

/// `files` is `None` for an agent that has not started yet.
fn read_all(earlier: &[AgentFiles], files: Option<AgentFiles>) -> std::io::Result<Value> {
    let mut before = vec![];
    let mut deleted = false;
    for files in earlier {
        match files.read() {
            Ok((events, _)) => before.extend(events),
            Err(e) if e.kind() == ErrorKind::NotFound => deleted |= files.outcome.exists(),
            Err(e) => eprintln!("left {} out of a transcript: {e}", files.log.display()),
        }
    }
    if deleted && files.is_none() && before.is_empty() {
        return Err(ErrorKind::NotFound.into());
    }
    let (events, last_event_at) = files.map(|f| f.read()).transpose()?.unzip();
    Ok(
        json!({"earlier": before, "events": events.unwrap_or_default(),
        "lastEventAt": last_event_at}),
    )
}

pub async fn load(
    State(state): State<Arc<AppState>>,
    UrlPath(agent): UrlPath<i64>,
) -> Result<Json<Value>, Failure> {
    let (run, spawned) = state
        .run_of(agent)
        .ok_or_else(|| refuse(StatusCode::NOT_FOUND, "no such agent"))?;
    let files = AgentFiles::of(&state, run, agent);
    let started = spawned || files.log.exists() || files.outcome.exists();
    let earlier = state.earlier_agents(agent);
    let earlier: Vec<_> = earlier
        .into_iter()
        .map(|agent| AgentFiles::of(&state, run, agent))
        .collect();
    let read = tokio::task::spawn_blocking(move || read_all(&earlier, started.then_some(files)))
        .await
        .map_err(|e| refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    read.map(Json).map_err(|e| match e.kind() {
        ErrorKind::NotFound => refuse(StatusCode::GONE, "transcript deleted"),
        _ => refuse(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()),
    })
}

/// The stream logs and the clips, each with its run. They need not exist.
fn files_of(state: &AppState, agents: &[(i64, i64)]) -> Vec<(i64, PathBuf)> {
    let (mut files, mut folders) = (vec![], BTreeMap::new());
    for &(run, agent) in agents {
        let of_agent = AgentFiles::of(state, run, agent);
        files.push((run, of_agent.log));
        folders.insert(run, of_agent.folder);
    }
    for (run, folder) in folders {
        files.extend(clips_in(&folder).into_iter().map(|clip| (run, clip)));
    }
    files
}

/// A work item counts only the runs that still have such a file, which Delete transcripts would
/// delete. A project counts every run, since a removal takes those without one too.
fn size(state: &AppState, project_id: i64, number: Option<i64>) -> Json<Value> {
    let agents = state.agents_of(project_id, number);
    let (mut runs, mut bytes) = (BTreeSet::new(), 0);
    for (run, file) in files_of(state, &agents) {
        if let Ok(file) = std::fs::symlink_metadata(file) {
            runs.insert(run);
            bytes += file.len();
        }
    }
    if number.is_none() {
        runs.extend(agents.iter().map(|(run, _)| run));
    }
    Json(json!({"runs": runs.len(), "bytes": bytes}))
}

pub async fn size_of_project(
    State(state): State<Arc<AppState>>,
    UrlPath(project_id): UrlPath<i64>,
) -> Json<Value> {
    size(&state, project_id, None)
}

pub async fn size_of_work_item(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
) -> Json<Value> {
    size(&state, project_id, Some(number))
}

pub async fn delete(
    State(state): State<Arc<AppState>>,
    UrlPath((project_id, number)): UrlPath<(i64, i64)>,
    // Unread: only a JSON request makes the browser stop another site from sending it.
    _: Json<Value>,
) -> Result<Json<Value>, Failure> {
    if state.project(project_id).is_none() {
        return Err(refuse(StatusCode::NOT_FOUND, "no such project"));
    }
    state.check_not_others(project_id, number)?;
    // Read before the check, so an agent that starts right after it keeps its log.
    let files = files_of(&state, &state.agents_of(project_id, Some(number)));
    state.check_idle(project_id, number)?;
    let deleted = files
        .into_iter()
        .try_for_each(|(_, file)| match std::fs::remove_file(&file) {
            Err(e) if e.kind() != ErrorKind::NotFound => {
                let message = format!("Could not delete {}: {e}", file.display());
                Err(refuse(StatusCode::INTERNAL_SERVER_ERROR, message))
            }
            _ => Ok(()),
        });
    let _ = state.changes.send(());
    deleted.map(|()| Json(json!({})))
}
