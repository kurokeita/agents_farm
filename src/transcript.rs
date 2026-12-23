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
    for files in earlier {
        match files.read() {
            Ok((events, _)) => before.extend(events),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => eprintln!("left {} out of a transcript: {e}", files.log.display()),
        }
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
