use std::convert::Infallible;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use rust_embed::RustEmbed;
use tokio::time::{Instant, interval_at};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::{BroadcastStream, IntervalStream};

mod agent;
mod azure;
mod branch;
mod farmhands;
mod feedback;
mod filters;
mod folders;
mod holds;
mod inbox;
#[cfg(test)]
mod live;
mod moves;
mod plots;
mod poll;
mod processes;
mod projects;
mod removal;
mod review;
mod run_settings;
mod runs;
mod settings;
mod setup;
mod stages;
mod stream;
mod tab_title;
mod threads;
mod tracker_writes;
mod transcript;
mod work_items;
use projects::AppState;
use runs::{clip, reply, restart, rework, teardown};

#[derive(RustEmbed)]
#[folder = "web/dist"]
#[allow_missing = true]
struct Bundle;

struct Config {
    data_dir: PathBuf,
    port: u16,
    poll_interval: Duration,
    heartbeat: Duration,
    grace: Duration,
    max_farmhands: NonZeroU16,
}

fn env_or<T: std::str::FromStr>(name: &str, default: T) -> T {
    match std::env::var(name) {
        Ok(v) => v
            .parse()
            .unwrap_or_else(|_| panic!("{name} is not a valid value: {v:?}")),
        Err(_) => default,
    }
}

impl Config {
    fn from_env() -> Config {
        Config {
            data_dir: std::env::var_os("AGENTS_FARM_DATA_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    let home = std::env::var_os("HOME").expect("HOME is not set");
                    PathBuf::from(home).join(".agents_farm")
                }),
            port: env_or("AGENTS_FARM_PORT", 4510),
            poll_interval: Duration::from_millis(env_or("AGENTS_FARM_POLL_INTERVAL_MS", 60_000)),
            heartbeat: Duration::from_millis(env_or("AGENTS_FARM_HEARTBEAT_MS", 15_000)),
            grace: Duration::from_millis(env_or("AGENTS_FARM_GRACE_MS", 10_000)),
            max_farmhands: env_or("AGENTS_FARM_MAX_FARMHANDS", NonZeroU16::new(24).unwrap()),
        }
    }
}

/// Through SQLite, whose POSIX lock belongs to this process alone. The lock of `File::lock` is shared with
/// each child until its program starts, so it can outlive a factory that was killed.
fn lock(file: &Path) -> rusqlite::Result<Connection> {
    // The default VFS can fall back to a lock file on macOS, which stays after a kill.
    let lock = Connection::open_with_flags_and_vfs(file, OpenFlags::default(), "unix-excl")
        .expect("open lock file");
    lock.busy_timeout(Duration::ZERO)?;
    // In memory, since a journal file would stay in the folder after a kill.
    lock.execute_batch("PRAGMA journal_mode = MEMORY; BEGIN EXCLUSIVE")?;
    Ok(lock)
}

/// Holds the data folder until the connection is closed: a second factory on it would take the agents of
/// the first one for orphans and kill them.
fn lock_data_dir(config: &Config) -> Option<Connection> {
    std::fs::create_dir_all(&config.data_dir).expect("create data folder");
    match lock(&config.data_dir.join("lock")) {
        Ok(lock) => Some(lock),
        Err(e) if e.sqlite_error_code() == Some(ErrorCode::DatabaseBusy) => {
            let folder = config.data_dir.display();
            eprintln!(
                "Another factory already runs on the data folder {folder}. Stop it, or set AGENTS_FARM_DATA_DIR to another folder"
            );
            std::process::exit(1);
        }
        // Not every file system has locks.
        Err(e) => {
            eprintln!("could not lock the data folder: {e}");
            None
        }
    }
}

fn open_db(config: &Config) -> Connection {
    Connection::open(config.data_dir.join("agents_farm.sqlite")).expect("open SQLite file")
}

fn snapshot_event(state: &AppState) -> Event {
    Event::default().event("snapshot").data(state.snapshot())
}

async fn events(state: Arc<AppState>, heartbeat: Duration) -> impl IntoResponse {
    let changes = BroadcastStream::new(state.changes.subscribe()).map({
        let state = state.clone();
        move |_| snapshot_event(&state)
    });
    let transcript = BroadcastStream::new(state.transcript.subscribe()).map(|event| match event {
        Ok(event) => Event::default().event("agent").data(event),
        // This page read too slowly and lost some events, so it must load its transcript again.
        Err(_) => Event::default().event("missed").data("{}"),
    });
    // A named event with data: EventSource shows the page's watchdog no comment and no empty event.
    let heartbeats = IntervalStream::new(interval_at(Instant::now() + heartbeat, heartbeat))
        .map(|_| Event::default().event("heartbeat").data("{}"));
    let stream = tokio_stream::once(snapshot_event(&state))
        .chain(changes.merge(transcript).merge(heartbeats))
        .map(Ok::<_, Infallible>);
    ([("x-accel-buffering", "no")], Sse::new(stream))
}

async fn bundle_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path == "api" || path.starts_with("api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    match Bundle::get(path).or_else(|| Bundle::get("index.html")) {
        Some(file) => (
            [(header::CONTENT_TYPE, file.metadata.mimetype().to_string())],
            file.data,
        )
            .into_response(),
        None => (
            StatusCode::NOT_FOUND,
            "frontend bundle missing: run `pnpm build`",
        )
            .into_response(),
    }
}

/// A website can point its own name at this machine (DNS rebinding). The browser then counts its
/// page as this origin, so only the name the request was sent under tells it apart.
async fn local_names_only(request: Request, next: Next) -> Response {
    let host = request.headers().get(header::HOST);
    let host = host.and_then(|h| h.to_str().ok()).unwrap_or_default();
    let name = host.rsplit_once(':').map_or(host, |(name, _port)| name);
    if matches!(name, "localhost" | "127.0.0.1") {
        next.run(request).await
    } else {
        let message = "the factory answers under localhost and 127.0.0.1 only";
        (StatusCode::FORBIDDEN, message).into_response()
    }
}

#[tokio::main]
async fn main() {
    let config = Config::from_env();
    let _lock = lock_data_dir(&config);
    let db = open_db(&config);
    // Absolute, since git and the agents run in other folders.
    let data_dir = config.data_dir.canonicalize().expect("find data folder");
    let max_farmhands = config.max_farmhands.get().into();
    let state = AppState::new(
        db,
        data_dir,
        config.poll_interval,
        config.grace,
        max_farmhands,
    );
    restart::recover(&state).await;
    tokio::spawn(tracker_writes::watch(state.clone()));
    let app = Router::new()
        .route(
            "/api/events",
            get(move |State(state)| events(state, config.heartbeat)),
        )
        .route("/api/folders", get(folders::list))
        .route("/api/projects", post(projects::add))
        .route("/api/projects/{id}", put(projects::edit))
        .route("/api/projects/{id}/remove", post(removal::remove))
        .route("/api/projects/{id}/poll", post(poll::refresh_project))
        .route(
            "/api/projects/{id}/transcripts",
            get(transcript::size_of_project),
        )
        .route("/api/projects/{id}/filters/{panel}", put(filters::save))
        .route("/api/run-defaults", put(run_settings::save_defaults))
        .route("/api/farmhand-limit", put(farmhands::save_limit))
        .route("/api/tab-title-prefix", put(tab_title::save_prefix))
        .route("/api/hide-others", put(filters::save_hide_others))
        .route(
            "/api/projects/{id}/work-items/{number}/triage",
            post(runs::triage),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/work",
            post(runs::work),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/refresh",
            post(poll::refresh_one),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/move",
            post(moves::make),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/unsaved",
            get(teardown::unsaved),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/teardown",
            post(teardown::start),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/rework",
            get(rework::list).post(rework::start),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/threads",
            get(threads::list),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/related",
            get(poll::list_related),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/transcripts",
            get(transcript::size_of_work_item),
        )
        .route(
            "/api/projects/{id}/work-items/{number}/delete-transcripts",
            post(transcript::delete),
        )
        .route("/api/runs/{id}/pause", post(runs::pause))
        .route("/api/runs/{id}/stop", post(runs::stop))
        .route("/api/runs/{id}/retry", post(runs::retry))
        .route("/api/runs/{id}/continue", post(runs::retry))
        .route("/api/runs/{id}/setup", post(runs::set_up_again))
        .route("/api/runs/{id}/feedback", post(feedback::send))
        .route("/api/agents/{agent}/transcript", get(transcript::load))
        .route("/api/agents/{agent}/clip", get(clip::play))
        .route("/api/inbox/{id}/answer", post(inbox::answer))
        .route("/api/inbox/{id}/dismiss", post(inbox::dismiss))
        .route("/api/inbox/{id}/post", post(reply::post))
        .route("/api/inbox/{id}/skip", post(reply::skip))
        .fallback(bundle_file)
        .layer(middleware::from_fn(local_names_only))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(("127.0.0.1", config.port))
        .await
        .expect("bind port");
    println!("listening on http://{}", listener.local_addr().unwrap());
    eprintln!(
        "data folder {}, poll interval {:?}",
        config.data_dir.display(),
        config.poll_interval
    );
    axum::serve(listener, app).await.unwrap();
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write, pipe};
    use std::os::unix::process::CommandExt;

    use super::*;

    #[test]
    fn a_child_whose_program_has_not_started_does_not_keep_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lock");
        let held = lock(&file).unwrap();
        let (mut forked, tell) = pipe().unwrap();
        let (wait, mut go_on) = pipe().unwrap();
        let mut child = std::process::Command::new("true");
        let stay = move || {
            (&tell).write_all(b"x")?;
            (&wait).read_exact(&mut [0])
        };
        // SAFETY: between fork and exec it only writes to one pipe and reads from another.
        unsafe { child.pre_exec(stay) };
        let child = std::thread::spawn(move || child.status());
        forked.read_exact(&mut [0]).unwrap();

        drop(held);
        let again = lock(&file);

        go_on.write_all(b"x").unwrap();
        assert!(child.join().unwrap().unwrap().success());
        again.unwrap();
    }
}
