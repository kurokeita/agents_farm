use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Host {
    child: Child,
    base: String,
}

impl Host {
    fn start(data_dir: &Path) -> Host {
        let mut child = Command::new(env!("CARGO_BIN_EXE_agents_farm"))
            .env("AGENTS_FARM_DATA_DIR", data_dir)
            .env("AGENTS_FARM_PORT", "0")
            .env("AGENTS_FARM_HEARTBEAT_MS", "200")
            .env("AGENTS_FARM_POLL_INTERVAL_MS", "100")
            .stdout(Stdio::piped())
            .spawn()
            .expect("start host");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let base = line
            .trim()
            .strip_prefix("listening on ")
            .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
            .to_string();
        Host { child, base }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn read_events(base: &str, n: usize) -> Vec<(String, String)> {
    let mut res = reqwest::get(format!("{base}/api/events")).await.unwrap();
    assert_eq!(res.status(), 200);
    assert_eq!(
        res.headers()["content-type"].to_str().unwrap(),
        "text/event-stream"
    );
    assert_eq!(res.headers()["x-accel-buffering"], "no");
    let mut buf = String::new();
    let mut events = Vec::new();
    while events.len() < n {
        let chunk = tokio::time::timeout(Duration::from_secs(5), res.chunk())
            .await
            .expect("stream went quiet")
            .unwrap()
            .expect("stream ended");
        buf.push_str(std::str::from_utf8(&chunk).unwrap());
        while let Some(end) = buf.find("\n\n") {
            let block: String = buf.drain(..end + 2).collect();
            let (mut name, mut data) = (String::new(), String::new());
            for l in block.lines() {
                if let Some(v) = l.strip_prefix("event: ") {
                    name = v.into();
                } else if let Some(v) = l.strip_prefix("data: ") {
                    data = v.into();
                }
            }
            events.push((name, data));
        }
    }
    events
}

#[tokio::test]
async fn stream_starts_with_snapshot_then_heartbeats() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());

    let events = read_events(&host.base, 2).await;

    assert_eq!(events[0].0, "snapshot");
    let snapshot: serde_json::Value = serde_json::from_str(&events[0].1).unwrap();
    assert_eq!(
        snapshot,
        serde_json::json!({"farm": {"projects": []}, "inbox": []})
    );
    assert_eq!(events[1].0, "heartbeat");
}

#[tokio::test]
async fn two_instances_keep_their_own_sqlite_files() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let host_a = Host::start(a.path());
    let host_b = Host::start(b.path());

    assert_ne!(host_a.base, host_b.base);
    assert!(a.path().join("agents_farm.sqlite").is_file());
    assert!(b.path().join("agents_farm.sqlite").is_file());
    assert_eq!(read_events(&host_b.base, 1).await[0].0, "snapshot");
    assert_eq!(read_events(&host_a.base, 1).await[0].0, "snapshot");
}

#[tokio::test]
async fn unknown_api_path_is_404() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let res = reqwest::get(format!("{}/api/nope", host.base))
        .await
        .unwrap();
    assert_eq!(res.status(), 404);
}
