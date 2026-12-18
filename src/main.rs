use std::convert::Infallible;
use std::path::PathBuf;
use std::time::Duration;

use axum::Router;
use axum::http::{StatusCode, Uri, header};
use axum::response::sse::{Event, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use rust_embed::RustEmbed;
use tokio::time::{Instant, interval_at};
use tokio_stream::StreamExt;
use tokio_stream::wrappers::IntervalStream;

#[derive(RustEmbed)]
#[folder = "web/dist"]
#[allow_missing = true]
struct Bundle;

struct Config {
    data_dir: PathBuf,
    port: u16,
    poll_interval: Duration,
    heartbeat: Duration,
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
        }
    }
}

fn open_db(config: &Config) -> rusqlite::Connection {
    std::fs::create_dir_all(&config.data_dir).expect("create data folder");
    rusqlite::Connection::open(config.data_dir.join("agents_farm.sqlite"))
        .expect("open SQLite file")
}

async fn events(heartbeat: Duration) -> impl IntoResponse {
    let snapshot = Event::default()
        .event("snapshot")
        .data(r#"{"farm":{"projects":[]},"inbox":[]}"#);
    // A named event, not a comment: EventSource never shows comments to the page's watchdog.
    let heartbeats = IntervalStream::new(interval_at(Instant::now() + heartbeat, heartbeat))
        .map(|_| Event::default().event("heartbeat").data(""));
    let stream = tokio_stream::once(snapshot)
        .chain(heartbeats)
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
            "frontend bundle missing: run `npm run build`",
        )
            .into_response(),
    }
}

#[tokio::main]
async fn main() {
    let config = Config::from_env();
    let _db = open_db(&config);
    let heartbeat = config.heartbeat;
    let app = Router::new()
        .route("/api/events", get(move || events(heartbeat)))
        .fallback(bundle_file);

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
