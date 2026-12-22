use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

struct Host {
    child: Child,
    base: String,
    fakes: tempfile::TempDir,
}

impl Host {
    fn start(data_dir: &Path) -> Host {
        Host::start_with(data_dir, serde_json::json!({}))
    }

    /// Starts the host with the fakes first on PATH, replaying `scenario`.
    fn start_with(data_dir: &Path, scenario: serde_json::Value) -> Host {
        let fakes = tempfile::tempdir().unwrap();
        for fake in ["gh", "claude"] {
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("fakes")
                .join(fake);
            std::os::unix::fs::symlink(source, fakes.path().join(fake)).unwrap();
        }
        let scenario_file = fakes.path().join("scenario.json");
        std::fs::write(&scenario_file, scenario.to_string()).unwrap();
        let path = format!(
            "{}:{}",
            fakes.path().display(),
            std::env::var("PATH").unwrap()
        );
        let mut child = Command::new(env!("CARGO_BIN_EXE_agents_farm"))
            .env("PATH", path)
            .env("AGENTS_FARM_FAKE_SCENARIO", scenario_file)
            .env("AGENTS_FARM_DATA_DIR", data_dir)
            .env("AGENTS_FARM_PORT", "0")
            .env("AGENTS_FARM_HEARTBEAT_MS", "200")
            .env("AGENTS_FARM_POLL_INTERVAL_MS", "100")
            .env("CLAUDECODE", "1")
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
        Host { child, base, fakes }
    }

    /// The fake rereads its scenario on every call; a rename swaps it in whole.
    fn script(&self, scenario: &serde_json::Value) {
        let next = self.fakes.path().join("next.json");
        std::fs::write(&next, scenario.to_string()).unwrap();
        std::fs::rename(next, self.fakes.path().join("scenario.json")).unwrap();
    }

    /// What the fakes recorded under `key`: `gh` writes, `claude` spawns or its `stdin` lines.
    fn calls(&self, key: &str) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.fakes.path().join("calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|call| call.get(key).is_some())
            .collect()
    }

    /// The arguments of each `gh issue edit` after the repo.
    fn tracker_writes(&self) -> Vec<String> {
        self.calls("gh")
            .iter()
            .map(|call| {
                let args: Vec<_> = call["gh"].as_array().unwrap()[5..]
                    .iter()
                    .map(|arg| arg.as_str().unwrap())
                    .collect();
                args.join(" ")
            })
            .collect()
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
        serde_json::json!({
            "farm": {
                "projects": [],
                "polls": {},
                "farmhands": {"limit": 12, "busy": []},
            },
            "inbox": [],
        })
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

fn auth_scenario(tracker_exit: i32, repo_exit: i32) -> serde_json::Value {
    let tracker_call = [
        "issue",
        "list",
        "--repo",
        "acme/widgets",
        "--state",
        "all",
        "--limit",
        "1",
        "--json",
        "number",
    ];
    serde_json::json!({"gh": [
        {"args": tracker_call, "stdout": "[]",
         "stderr": if tracker_exit == 0 { "" } else { "HTTP 404: Not Found" }, "exit": tracker_exit},
        {"args": ["repo", "view", "acme/widgets", "--json", "nameWithOwner"], "stdout": "{}",
         "stderr": if repo_exit == 0 { "" } else { "no access to repo" }, "exit": repo_exit},
    ]})
}

/// A throwaway clone whose `origin` is `origin_url`. `None` leaves the clone without an origin.
fn clone_with_origin(origin_url: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir.path())
            .status()
            .unwrap();
        assert!(status.success());
    };
    git(&["init", "-q"]);
    if let Some(url) = origin_url {
        git(&["remote", "add", "origin", url]);
    }
    dir
}

fn project_body(clone: &Path, tracker_url: &str) -> serde_json::Value {
    serde_json::json!({
        "name": "Widgets", "tracker": "github", "trackerUrl": tracker_url,
        "clonePath": clone.to_str().unwrap(),
    })
}

async fn send(
    method: reqwest::Method,
    host: &Host,
    path: &str,
    body: &serde_json::Value,
) -> (u16, serde_json::Value) {
    let res = reqwest::Client::new()
        .request(method, format!("{}{path}", host.base))
        .json(body)
        .send()
        .await
        .unwrap();
    (res.status().as_u16(), res.json().await.unwrap())
}

async fn projects(host: &Host) -> serde_json::Value {
    let events = read_events(&host.base, 1).await;
    let snapshot: serde_json::Value = serde_json::from_str(&events[0].1).unwrap();
    snapshot["farm"]["projects"].clone()
}

#[tokio::test]
async fn add_project_reads_origin_passes_auth_and_survives_restart() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("git@github.com:acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));

    let (status, body) = send(
        reqwest::Method::POST,
        &host,
        "/api/projects",
        &project_body(clone.path(), "https://github.com/acme/widgets"),
    )
    .await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"], serde_json::Value::Null);
    let saved = &body["project"];
    assert_eq!(saved["name"], "Widgets");
    assert_eq!(saved["tracker"], "github");
    assert_eq!(saved["repoUrl"], "git@github.com:acme/widgets.git");
    assert_eq!(projects(&host).await, serde_json::json!([saved]));
    drop(host);

    let restarted = Host::start(data.path());
    assert_eq!(projects(&restarted).await, serde_json::json!([saved]));
}

#[tokio::test]
async fn nothing_is_written_into_the_clone() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let before = std::fs::read_dir(clone.path()).unwrap().count();

    send(
        reqwest::Method::POST,
        &host,
        "/api/projects",
        &project_body(clone.path(), "https://github.com/acme/widgets/"),
    )
    .await;

    assert_eq!(std::fs::read_dir(clone.path()).unwrap().count(), before);
}

#[tokio::test]
async fn edit_project_changes_the_saved_values() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let url = "https://github.com/acme/widgets";
    let (_, added) = send(
        reqwest::Method::POST,
        &host,
        "/api/projects",
        &project_body(clone.path(), url),
    )
    .await;
    let id = added["project"]["id"].as_i64().unwrap();

    let mut edit = project_body(clone.path(), url);
    edit["name"] = "Renamed".into();
    let (status, body) = send(
        reqwest::Method::PUT,
        &host,
        &format!("/api/projects/{id}"),
        &edit,
    )
    .await;

    assert_eq!(status, 200, "{body}");
    let listed = projects(&host).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["name"], "Renamed");
    assert_eq!(listed[0]["id"], id);
}

#[tokio::test]
async fn edit_of_an_unknown_project_is_404() {
    let data = tempfile::tempdir().unwrap();
    let clone = clone_with_origin(Some("https://github.com/acme/widgets.git"));
    let host = Host::start_with(data.path(), auth_scenario(0, 0));

    let (status, _) = send(
        reqwest::Method::PUT,
        &host,
        "/api/projects/99",
        &project_body(clone.path(), "https://github.com/acme/widgets"),
    )
    .await;

    assert_eq!(status, 404);
}

#[tokio::test]
async fn failed_auth_check_still_saves_and_warns() {
    for (scenario, shown) in [
        (auth_scenario(1, 0), "HTTP 404: Not Found"),
        (auth_scenario(0, 1), "no access to repo"),
    ] {
        let (data, clone) = (
            tempfile::tempdir().unwrap(),
            clone_with_origin(Some("https://github.com/acme/widgets.git")),
        );
        let host = Host::start_with(data.path(), scenario);

        let (status, body) = send(
            reqwest::Method::POST,
            &host,
            "/api/projects",
            &project_body(clone.path(), "https://github.com/acme/widgets"),
        )
        .await;

        assert_eq!(status, 200, "{body}");
        assert!(body["warning"].as_str().unwrap().contains(shown), "{body}");
        assert_eq!(projects(&host).await.as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn clone_on_the_other_host_is_refused_and_not_saved() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://gitlab.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));

    let (status, body) = send(
        reqwest::Method::POST,
        &host,
        "/api/projects",
        &project_body(clone.path(), "https://github.com/acme/widgets"),
    )
    .await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("gitlab.com"));
    assert_eq!(projects(&host).await, serde_json::json!([]));
}

async fn folders(host: &Host, path: &str) -> (u16, serde_json::Value) {
    let res = reqwest::Client::new()
        .get(format!("{}/api/folders", host.base))
        .query(&[("path", path)])
        .send()
        .await
        .unwrap();
    (res.status().as_u16(), res.json().await.unwrap())
}

#[tokio::test]
async fn folder_listing_shows_sorted_subfolders_and_the_parent() {
    let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for name in ["beta", "alpha", ".hidden"] {
        std::fs::create_dir(root.path().join(name)).unwrap();
    }
    std::fs::write(root.path().join("file.txt"), "").unwrap();
    let host = Host::start(data.path());
    let path = root.path().canonicalize().unwrap();

    let (status, body) = folders(&host, path.to_str().unwrap()).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["path"], path.to_str().unwrap());
    assert_eq!(body["parent"], path.parent().unwrap().to_str().unwrap());
    assert_eq!(body["folders"], serde_json::json!(["alpha", "beta"]));
}

#[tokio::test]
async fn folder_listing_without_a_path_starts_at_home() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start(data.path());

    let res = reqwest::get(format!("{}/api/folders", host.base))
        .await
        .unwrap();

    assert_eq!(res.status(), 200);
    let body: serde_json::Value = res.json().await.unwrap();
    assert_eq!(body["path"], std::env::var("HOME").unwrap());
}

#[tokio::test]
async fn folder_listing_refuses_relative_paths_and_non_folders() {
    let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = root.path().join("file.txt");
    std::fs::write(&file, "").unwrap();
    let host = Host::start(data.path());

    for path in ["relative/path", file.to_str().unwrap(), "/no/such/folder"] {
        let (status, body) = folders(&host, path).await;
        assert_eq!(status, 400, "{path}: {body}");
        assert!(body["error"].is_string());
    }
}

#[tokio::test]
async fn a_github_project_needs_a_github_tracker_url() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://gitlab.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));

    let (status, body) = send(
        reqwest::Method::POST,
        &host,
        "/api/projects",
        &project_body(clone.path(), "https://gitlab.com/acme/widgets"),
    )
    .await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("github.com"));
    assert_eq!(projects(&host).await, serde_json::json!([]));
}

#[tokio::test]
async fn clone_without_origin_or_not_a_clone_is_refused() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let url = "https://github.com/acme/widgets";
    let no_origin = clone_with_origin(None);
    let not_a_clone = tempfile::tempdir().unwrap();
    let missing = not_a_clone.path().join("missing");

    for path in [no_origin.path(), not_a_clone.path(), missing.as_path()] {
        let (status, body) = send(
            reqwest::Method::POST,
            &host,
            "/api/projects",
            &project_body(path, url),
        )
        .await;
        assert_eq!(status, 400, "{body}");
        assert!(body["error"].as_str().unwrap().contains("origin"), "{body}");
    }
    assert_eq!(projects(&host).await, serde_json::json!([]));
}

#[tokio::test]
async fn azure_devops_cannot_be_saved_yet() {
    let data = tempfile::tempdir().unwrap();
    let clone = clone_with_origin(Some("https://dev.azure.com/acme/widgets/_git/widgets"));
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let mut body = project_body(clone.path(), "https://dev.azure.com/acme/widgets");
    body["tracker"] = "azure_devops".into();

    let (status, _) = send(reqwest::Method::POST, &host, "/api/projects", &body).await;

    assert_eq!(status, 400);
    assert_eq!(projects(&host).await, serde_json::json!([]));
}

#[tokio::test]
async fn open_streams_get_a_fresh_snapshot_when_a_project_is_added() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let mut stream = reqwest::get(format!("{}/api/events", host.base))
        .await
        .unwrap();
    stream.chunk().await.unwrap().expect("first snapshot");

    send(
        reqwest::Method::POST,
        &host,
        "/api/projects",
        &project_body(clone.path(), "https://github.com/acme/widgets"),
    )
    .await;

    let mut seen = String::new();
    while !seen.contains(r#""name":"Widgets""#) {
        let chunk = tokio::time::timeout(Duration::from_secs(5), stream.chunk())
            .await
            .expect("no snapshot after the add")
            .unwrap()
            .expect("stream ended");
        seen.push_str(std::str::from_utf8(&chunk).unwrap());
    }
}

const ISSUES_QUERY: &str = include_str!("../src/github_issues.graphql");
// Recorded from this repository with a page size of 20, so the replay spans three pages.
const RECORDED_ISSUES: &str = include_str!("../fakes/fixtures/github-issues-paged.json");

fn poll_scenario(issues: &str, exit: i32) -> serde_json::Value {
    let repo = "kurokeita/agents_farm";
    let query = format!("query={ISSUES_QUERY}");
    serde_json::json!({"gh": [
        {"args": ["api", "graphql", "--paginate", "--slurp", "-f", "owner=kurokeita",
                  "-f", "name=agents_farm", "-f", "operationName=Issues", "-f", query],
         "stdout": if exit == 0 { issues } else { "" },
         "stderr": if exit == 0 { "" } else { "gh: HTTP 401: Bad credentials" }, "exit": exit},
        {"args": ["issue", "list", "--repo", repo, "--state", "all", "--limit", "1", "--json", "number"],
         "stdout": "[]"},
        {"args": ["repo", "view", repo, "--json", "nameWithOwner"], "stdout": "{}"},
    ]})
}

async fn poll_until(host: &Host, done: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
    let first_poll = |snapshot: &serde_json::Value| {
        let polls = snapshot["farm"]["polls"].as_object()?;
        polls.values().next().cloned()
    };
    let snapshot = snapshot_until(host, |s| first_poll(s).is_some_and(|p| done(&p))).await;
    first_poll(&snapshot).unwrap()
}

async fn snapshot_until(
    host: &Host,
    done: impl Fn(&serde_json::Value) -> bool,
) -> serde_json::Value {
    let mut res = reqwest::get(format!("{}/api/events", host.base))
        .await
        .unwrap();
    let mut buf = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let chunk = tokio::time::timeout_at(deadline, res.chunk())
            .await
            .expect("no matching snapshot")
            .unwrap()
            .expect("stream ended");
        buf.push_str(std::str::from_utf8(&chunk).unwrap());
        while let Some(end) = buf.find("\n\n") {
            let block: String = buf.drain(..end + 2).collect();
            let Some(data) = block.strip_prefix("event: snapshot\ndata: ") else {
                continue;
            };
            let snapshot: serde_json::Value = serde_json::from_str(data.trim()).unwrap();
            if done(&snapshot) {
                return snapshot;
            }
        }
    }
}

fn item(poll: &serde_json::Value, number: u64) -> Option<&serde_json::Value> {
    poll["workItems"]
        .as_array()?
        .iter()
        .find(|w| w["number"] == number)
}

async fn add_this_repo(host: &Host) -> tempfile::TempDir {
    let clone = clone_with_origin(Some("https://github.com/kurokeita/agents_farm.git"));
    let (status, body) = send(
        reqwest::Method::POST,
        host,
        "/api/projects",
        &project_body(clone.path(), "https://github.com/kurokeita/agents_farm"),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    clone
}

#[tokio::test]
async fn a_poll_derives_work_items_and_follows_changes_between_polls() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(RECORDED_ISSUES, 0));
    let _clone = add_this_repo(&host).await;

    let poll = poll_until(&host, |p| p["workItems"].is_array()).await;

    assert_eq!(poll["status"], "ok");
    assert_eq!(poll["workItems"].as_array().unwrap().len(), 44);
    let first = item(&poll, 1).unwrap();
    assert_eq!(
        (&first["state"], &first["owner"]),
        (&"done".into(), &"unassigned".into())
    );
    let ticket = item(&poll, 38).unwrap();
    assert_eq!(ticket["state"], "ready-for-agent");
    assert_eq!(
        ticket["title"],
        "Poll a project into the seed bag and warehouse"
    );
    assert_eq!(item(&poll, 45).unwrap()["state"], "ready-for-human");
    assert_eq!(item(&poll, 2).unwrap()["owner"], "mine");

    let mut changed: serde_json::Value = serde_json::from_str(RECORDED_ISSUES).unwrap();
    for page in changed.as_array_mut().unwrap() {
        for issue in page["data"]["repository"]["issues"]["nodes"]
            .as_array_mut()
            .unwrap()
        {
            match issue["number"].as_u64() {
                Some(38) => issue["assignees"]["nodes"] = serde_json::json!([{"login": "someone"}]),
                Some(39) => {
                    issue["state"] = "CLOSED".into();
                    issue["stateReason"] = "NOT_PLANNED".into();
                }
                _ => {}
            }
        }
    }
    host.script(&poll_scenario(&changed.to_string(), 0));

    let poll = poll_until(&host, |p| item(p, 39).is_none()).await;
    let ticket = item(&poll, 38).unwrap();
    assert_eq!(
        (&ticket["state"], &ticket["owner"]),
        (&"ready-for-agent".into(), &"other".into())
    );
    assert_eq!(poll["workItems"].as_array().unwrap().len(), 43);

    let db = std::fs::read(data.path().join("agents_farm.sqlite")).unwrap();
    let db = String::from_utf8_lossy(&db);
    assert!(
        !db.contains("Poll a project into the seed bag"),
        "tracker facts reached SQLite"
    );
}

#[tokio::test]
async fn a_failed_poll_marks_the_data_stale_until_a_good_poll() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(RECORDED_ISSUES, 0));
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;

    host.script(&poll_scenario(RECORDED_ISSUES, 1));
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(
        poll["workItems"].as_array().unwrap().len(),
        44,
        "items stay while stale"
    );

    host.script(&poll_scenario(RECORDED_ISSUES, 0));
    poll_until(&host, |p| p["status"] == "ok").await;
}

#[tokio::test]
async fn a_failed_first_poll_is_failed_not_waiting() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(RECORDED_ISSUES, 1));
    let _clone = add_this_repo(&host).await;

    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["workItems"], serde_json::Value::Null);
}

#[tokio::test]
async fn a_new_tracker_url_drops_the_old_work_items() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(RECORDED_ISSUES, 0));
    let clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;

    let (status, body) = send(
        reqwest::Method::PUT,
        &host,
        "/api/projects/1",
        &project_body(clone.path(), "https://github.com/acme/widgets"),
    )
    .await;
    assert_eq!(status, 200, "{body}");

    // acme/widgets has no scripted poll, so its polls fail and nothing refills the items.
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["workItems"], serde_json::Value::Null);
}

#[tokio::test]
async fn after_a_restart_the_first_poll_fills_the_work_items() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(RECORDED_ISSUES, 0));
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["workItems"].is_array()).await;
    drop(host);

    let restarted = Host::start_with(data.path(), poll_scenario(RECORDED_ISSUES, 0));
    let poll = poll_until(&restarted, |p| p["workItems"].is_array()).await;
    assert_eq!(poll["status"], "ok");
}

/// The recorded issues with some fields of some issues replaced.
fn issues_with(changes: &[(u64, serde_json::Value)]) -> String {
    let mut pages: serde_json::Value = serde_json::from_str(RECORDED_ISSUES).unwrap();
    for page in pages.as_array_mut().unwrap() {
        for issue in page["data"]["repository"]["issues"]["nodes"]
            .as_array_mut()
            .unwrap()
        {
            let number = issue["number"].as_u64().unwrap();
            for (_, change) in changes.iter().filter(|(n, _)| *n == number) {
                let fields = change.as_object().unwrap().clone();
                issue.as_object_mut().unwrap().extend(fields);
            }
        }
    }
    pages.to_string()
}

fn working(login: &str) -> serde_json::Value {
    serde_json::json!({"labels": {"nodes": []}, "assignees": {"nodes": [{"login": login}]}})
}

fn drafted(assignees: &[&str]) -> serde_json::Value {
    let logins: Vec<_> = assignees
        .iter()
        .map(|l| serde_json::json!({"login": l}))
        .collect();
    serde_json::json!({
        "assignees": {"nodes": logins},
        "closedByPullRequestsReferences": {"nodes": [{"number": 90, "isDraft": true, "state": "OPEN"}]},
    })
}

#[tokio::test]
async fn work_items_in_progress_get_plots_that_keep_their_place_across_a_restart() {
    let data = tempfile::tempdir().unwrap();
    let mut changes = vec![
        (41, working("kurokeita")),
        (39, drafted(&[])),
        (40, drafted(&["someone"])),
        (42, working("someone")),
    ];
    let host = Host::start_with(data.path(), poll_scenario(&issues_with(&changes), 0));
    let _clone = add_this_repo(&host).await;
    let poll = poll_until(&host, |p| p["status"] == "ok").await;
    assert_eq!(poll["plots"], serde_json::json!([39, 41]));

    changes.push((39, serde_json::json!({"state": "CLOSED"})));
    host.script(&poll_scenario(&issues_with(&changes), 0));
    poll_until(&host, |p| p["plots"] == serde_json::json!([null, 41])).await;
    drop(host);

    let restarted = Host::start_with(data.path(), poll_scenario(RECORDED_ISSUES, 1));
    let poll = poll_until(&restarted, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], serde_json::json!([null, 41]));
    assert_eq!(poll["workItems"], serde_json::Value::Null);
}

#[tokio::test]
async fn another_spelling_of_the_same_tracker_url_keeps_the_plots() {
    let data = tempfile::tempdir().unwrap();
    let issues = issues_with(&[(41, working("kurokeita"))]);
    let host = Host::start_with(data.path(), poll_scenario(&issues, 0));
    let clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["plots"] == serde_json::json!([41])).await;

    host.script(&poll_scenario(&issues, 1));
    let (status, body) = send(
        reqwest::Method::PUT,
        &host,
        "/api/projects/1",
        &project_body(
            clone.path(),
            "https://github.com/kurokeita/agents_farm.git/",
        ),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], serde_json::json!([41]));
}

#[tokio::test]
async fn a_new_tracker_url_clears_the_plots_for_good() {
    let data = tempfile::tempdir().unwrap();
    let issues = issues_with(&[(41, working("kurokeita"))]);
    let host = Host::start_with(data.path(), poll_scenario(&issues, 0));
    let clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["plots"] == serde_json::json!([41])).await;

    let (status, body) = send(
        reqwest::Method::PUT,
        &host,
        "/api/projects/1",
        &project_body(clone.path(), "https://github.com/acme/widgets"),
    )
    .await;
    assert_eq!(status, 200, "{body}");
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], serde_json::json!([null]));
    drop(host);

    let restarted = Host::start_with(data.path(), poll_scenario(&issues, 1));
    let poll = poll_until(&restarted, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], serde_json::json!([null]));
}

const TRIAGED: u64 = 41;
const CLAIM: &str = "--add-assignee @me";
const RELEASE: &str = "--remove-assignee @me";
const CLAUDE_RECORDING: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/fakes/fixtures/claude-triage.jsonl"
);

fn facts(labels: &[&str], assignees: &[&str]) -> serde_json::Value {
    let named = |key: &str, values: &[&str]| -> Vec<_> {
        values
            .iter()
            .map(|v| serde_json::json!({ key: v }))
            .collect()
    };
    serde_json::json!({
        "labels": {"nodes": named("name", labels)},
        "assignees": {"nodes": named("login", assignees)},
    })
}

/// The tracker with work item 41 as `facts` says, and a `claude` that replays the recording and
/// asks nothing, unless `claude` says otherwise. A `gh issue edit` whose change is not in `writes` fails.
fn triage_scenario(
    facts: serde_json::Value,
    writes: &[&str],
    claude: serde_json::Value,
) -> serde_json::Value {
    let issues = issues_with(&[(TRIAGED, facts)]);
    let pages: serde_json::Value = serde_json::from_str(&issues).unwrap();
    let issue = pages
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|page| {
            page["data"]["repository"]["issues"]["nodes"]
                .as_array()
                .unwrap()
        })
        .find(|issue| issue["number"] == TRIAGED)
        .unwrap();
    let one = serde_json::json!({"data": {
        "viewer": {"login": "kurokeita"}, "repository": {"issue": issue}}});
    let mut scenario = poll_scenario(&issues, 0);
    let gh = scenario["gh"].as_array_mut().unwrap();
    gh.push(serde_json::json!({
        "args": ["api", "graphql", "-F", format!("number={TRIAGED}"), "-f", "owner=kurokeita",
                 "-f", "name=agents_farm", "-f", "operationName=OneIssue",
                 "-f", format!("query={ISSUES_QUERY}")],
        "stdout": one.to_string(),
    }));
    for write in writes {
        let number = TRIAGED.to_string();
        let mut args = vec!["issue", "edit", &number, "--repo", "kurokeita/agents_farm"];
        args.extend(write.split(' '));
        gh.push(serde_json::json!({ "args": args }));
    }
    scenario["claude"] = serde_json::json!({"replay": CLAUDE_RECORDING, "asks": false});
    scenario["claude"]
        .as_object_mut()
        .unwrap()
        .extend(claude.as_object().unwrap().clone());
    scenario
}

fn done() -> serde_json::Value {
    serde_json::json!({"structured_output": {"status": "done", "summary": "Tagged and briefed."}})
}

fn git(folder: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

async fn wait_for(done: impl Fn() -> bool) {
    let waiting = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .expect("waited too long");
}

async fn read_to_stage_end(stream: &mut reqwest::Response) -> String {
    let mut seen = String::new();
    let reading = async {
        while !(seen.contains("\"stage-end\"") && seen.ends_with("\n\n")) {
            let chunk = stream.chunk().await.unwrap().expect("stream ended");
            seen.push_str(&String::from_utf8_lossy(&chunk));
        }
    };
    tokio::time::timeout(Duration::from_secs(10), reading)
        .await
        .expect("the stage never ended");
    seen
}

async fn busy_farmhands(host: &Host) -> serde_json::Value {
    let (_, snapshot) = read_events(&host.base, 1).await.remove(0);
    let snapshot: serde_json::Value = serde_json::from_str(&snapshot).unwrap();
    snapshot["farm"]["farmhands"]["busy"].clone()
}

struct TriageFarm {
    host: Host,
    data: tempfile::TempDir,
    clone: tempfile::TempDir,
    remote: tempfile::TempDir,
}

impl TriageFarm {
    async fn start(scenario: &serde_json::Value) -> TriageFarm {
        let data = tempfile::tempdir().unwrap();
        let host = Host::start_with(data.path(), scenario.clone());
        let clone = add_this_repo(&host).await;
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
        git(
            clone.path(),
            &["commit", "-q", "--allow-empty", "-m", "first"],
        );
        // The project needs a github.com origin when it is saved, and git a local one from here on.
        git(
            clone.path(),
            &[
                "remote",
                "set-url",
                "origin",
                remote.path().to_str().unwrap(),
            ],
        );
        git(clone.path(), &["push", "-q", "origin", "HEAD:main"]);
        poll_until(&host, |p| p["status"] == "ok").await;
        TriageFarm {
            host,
            data,
            clone,
            remote,
        }
    }

    async fn plant(&self) -> (u16, serde_json::Value) {
        let path = format!("/api/projects/1/work-items/{TRIAGED}/triage");
        send(
            reqwest::Method::POST,
            &self.host,
            &path,
            &serde_json::json!({}),
        )
        .await
    }

    async fn until(&self, state: &str, active: bool) -> serde_json::Value {
        poll_until(&self.host, |poll| {
            item(poll, TRIAGED).is_some_and(|w| {
                w["state"] == state && w["agentActive"] == active && w["pending"] == false
            })
        })
        .await
    }

    fn farmhand(waiting_on_dev: bool) -> serde_json::Value {
        serde_json::json!([{"farmhand": 0, "project": 1, "workItem": TRIAGED,
            "waitingOnDev": waiting_on_dev, "planted": true}])
    }

    fn worktrees(&self) -> usize {
        git(self.clone.path(), &["worktree", "list"])
            .lines()
            .count()
            - 1
    }

    fn run_file(&self, name: &str) -> std::path::PathBuf {
        self.data.path().join("runs/1").join(name)
    }

    /// A farm whose planted agent writes `lines` and then ends done.
    async fn asked(lines: &[serde_json::Value]) -> TriageFarm {
        let scenario =
            |claude| triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
        let farm = TriageFarm::start(&scenario(serde_json::json!({}))).await;
        let replay = farm.host.fakes.path().join("replay");
        let result = serde_json::json!({"type": "result", "subtype": "success"});
        let lines: Vec<_> = lines
            .iter()
            .chain([&result])
            .map(|l| l.to_string())
            .collect();
        std::fs::write(&replay, lines.join("\n")).unwrap();
        farm.host.script(&scenario(
            serde_json::json!({"replay": replay, "asks": true, "result": done()}),
        ));
        assert_eq!(farm.plant().await.0, 200);
        farm
    }

    async fn inbox_of(&self, count: usize) -> Vec<serde_json::Value> {
        let has_count = |s: &serde_json::Value| s["inbox"].as_array().unwrap().len() == count;
        let snapshot = snapshot_until(&self.host, has_count).await;
        snapshot["inbox"].as_array().unwrap().clone()
    }

    async fn answer(&self, entry: &serde_json::Value, answers: &[&str]) -> u16 {
        answer(&self.host, entry, answers).await
    }

    fn control_responses(&self) -> Vec<serde_json::Value> {
        let stdin = self.host.calls("stdin");
        stdin[1..].iter().map(|c| c["stdin"].clone()).collect()
    }
}

async fn answer(host: &Host, entry: &serde_json::Value, answers: &[&str]) -> u16 {
    let path = format!("/api/inbox/{}/answer", entry["id"]);
    let body = serde_json::json!({ "answers": answers });
    send(reqwest::Method::POST, host, &path, &body).await.0
}

fn request(id: &str, tool: &str, input: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({"type": "control_request", "request_id": id,
        "request": {"subtype": "can_use_tool", "tool_name": tool, "input": input}})
}

fn question(text: &str, multi_select: bool) -> serde_json::Value {
    let option = |label| serde_json::json!({"label": label, "description": ""});
    serde_json::json!({"question": text, "header": "Pick", "multiSelect": multi_select,
        "options": [option("One"), option("Two")]})
}

fn allowed(
    request: &str,
    input: &serde_json::Value,
    answers: serde_json::Value,
) -> serde_json::Value {
    let mut updated = input.clone();
    updated["answers"] = answers;
    serde_json::json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": request,
        "response": {"behavior": "allow", "updatedInput": updated}}})
}

#[tokio::test]
async fn a_question_waits_in_the_inbox_until_the_dev_answers_it() {
    let claude = serde_json::json!({"asks": true, "result": done()});
    let scenario = triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;

    let entries = farm.inbox_of(1).await;

    let entry = &entries[0];
    assert!(entry["createdAt"].as_u64().unwrap() > 1_700_000_000_000);
    assert_eq!(
        *entry,
        serde_json::json!({
            "id": entry["id"], "createdAt": entry["createdAt"],
            "kind": "question", "project": 1, "workItem": TRIAGED,
            "run": 1, "stage": "triage", "agent": 1,
            "title": "Question from triage · Farewell", "body": "Should the farewell say Bye or Goodbye?",
            "options": [
                {"label": "Bye", "description": "Short, informal farewell."},
                {"label": "Goodbye", "description": "Fuller, more formal farewell."},
            ],
            "multiSelect": false,
        })
    );
    let poll = farm.until("triaging", true).await;
    assert_eq!(poll["runs"][TRIAGED.to_string()][0]["state"], "running");
    assert_eq!(
        busy_farmhands(&farm.host).await,
        TriageFarm::farmhand(true),
        "the farmhand stands still"
    );
    assert!(farm.control_responses().is_empty());

    assert_eq!(farm.answer(entry, &[" "]).await, 400);
    assert_eq!(farm.answer(entry, &["Bye"]).await, 200);

    farm.inbox_of(0).await;
    farm.until("needs-info", false).await;
    let asked = serde_json::json!({"questions": [{
        "question": "Should the farewell say Bye or Goodbye?", "header": "Farewell",
        "options": entry["options"], "multiSelect": false}]});
    assert_eq!(
        farm.control_responses(),
        [allowed(
            "f742aa99-304e-449a-8e10-7bdad5473fc4",
            &asked,
            serde_json::json!({"Should the farewell say Bye or Goodbye?": "Bye"})
        )]
    );
    assert_eq!(farm.answer(entry, &["Bye"]).await, 404, "it closed");
}

#[tokio::test]
async fn every_question_of_a_request_is_an_entry_and_one_response_answers_them_all() {
    let input = serde_json::json!({"questions": [
        question("Which?", false), question("Which ones?", true), question("Why?", false)]});
    let farm = TriageFarm::asked(&[request("ask", "AskUserQuestion", &input)]).await;

    let entries = farm.inbox_of(3).await;

    let shown: Vec<_> = entries
        .iter()
        .map(|e| (e["body"].as_str().unwrap(), e["multiSelect"] == true))
        .collect();
    assert_eq!(
        shown,
        [("Which?", false), ("Which ones?", true), ("Why?", false)]
    );
    assert_eq!(farm.answer(&entries[1], &["One", "Two"]).await, 200);
    assert_eq!(farm.answer(&entries[2], &["Because I say so"]).await, 200);
    let left = farm.inbox_of(1).await;
    assert_eq!(left[0]["id"], entries[0]["id"]);
    assert!(farm.control_responses().is_empty(), "one is still open");
    assert_eq!(farm.answer(&entries[0], &["Two"]).await, 200);

    farm.until("needs-info", false).await;
    let answers = serde_json::json!({
        "Which?": "Two", "Which ones?": "One, Two", "Why?": "Because I say so"});
    assert_eq!(farm.control_responses(), [allowed("ask", &input, answers)]);
}

#[tokio::test]
async fn any_other_tool_and_an_unreadable_question_are_denied_and_the_run_goes_on() {
    let command = serde_json::json!({"command": "rm -r build"});
    let farm = TriageFarm::asked(&[
        request("a", "Bash", &command),
        request(
            "b",
            "AskUserQuestion",
            &serde_json::json!({"questions": []}),
        ),
    ])
    .await;

    farm.until("needs-info", false).await;

    let responses = farm.control_responses();
    assert_eq!(responses.len(), 2);
    for (response, (id, reason)) in responses
        .iter()
        .zip([("a", "no permission prompts"), ("b", "Ask again")])
    {
        assert_eq!(response["response"]["request_id"], id);
        let decision = &response["response"]["response"];
        assert_eq!(decision["behavior"], "deny");
        assert!(decision["message"].as_str().unwrap().contains(reason));
    }
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn a_result_does_not_end_the_stage_while_a_question_is_open() {
    let input = serde_json::json!({"questions": [question("Which?", false)]});
    let failed = serde_json::json!({"type": "result", "subtype": "error_during_execution"});
    let farm = TriageFarm::asked(&[request("ask", "AskUserQuestion", &input), failed]).await;
    let entries = farm.inbox_of(1).await;
    wait_for(|| {
        std::fs::read_to_string(farm.run_file("agent-1.jsonl"))
            .is_ok_and(|log| log.contains("error_during_execution"))
    })
    .await;

    assert_eq!(farm.answer(&entries[0], &["One"]).await, 200);

    farm.until("needs-info", false).await;
}

#[tokio::test]
async fn a_question_closes_when_its_agent_dies() {
    let input = serde_json::json!({"questions": [question("Which?", false)]});
    let farm = TriageFarm::asked(&[request("ask", "AskUserQuestion", &input)]).await;
    let entries = farm.inbox_of(1).await;
    let pid = farm.host.calls("claude")[0]["pid"].to_string();

    assert!(Command::new("kill").arg(pid).status().unwrap().success());

    farm.inbox_of(0).await;
    assert_eq!(farm.answer(&entries[0], &["One"]).await, 404);
}

#[tokio::test]
async fn an_open_question_is_stored_but_cannot_be_answered_after_a_restart() {
    let input = serde_json::json!({"questions": [question("Which?", false)]});
    let farm = TriageFarm::asked(&[request("ask", "AskUserQuestion", &input)]).await;
    let entries = farm.inbox_of(1).await;

    drop(farm.host);
    let restarted = Host::start(farm.data.path());

    let snapshot = snapshot_until(&restarted, |_| true).await;
    assert_eq!(snapshot["inbox"], serde_json::json!(entries));
    assert_eq!(answer(&restarted, &entries[0], &["One"]).await, 409);
}

#[tokio::test]
async fn plant_triages_each_seed_group_to_the_tag_the_agent_left() {
    for (labels, start_writes) in [
        (vec![], vec![CLAIM]),
        (vec!["needs-info"], vec![CLAIM]),
        (
            vec!["ready-for-human"],
            vec![CLAIM, "--remove-label ready-for-human"],
        ),
    ] {
        let gate = tempfile::tempdir().unwrap();
        let until = gate.path().join("go");
        let claude = serde_json::json!({"result": done(), "until": until});
        let farm = TriageFarm::start(&triage_scenario(
            facts(&labels, &[]),
            &start_writes,
            claude.clone(),
        ))
        .await;
        // The clone falls behind the remote, so the worktree shows which one it was cut from.
        git(
            farm.clone.path(),
            &["commit", "-q", "--allow-empty", "-m", "second"],
        );
        git(farm.clone.path(), &["push", "-q", "origin", "HEAD:main"]);
        git(farm.clone.path(), &["reset", "-q", "--hard", "HEAD~1"]);

        let (status, body) = farm.plant().await;

        assert_eq!(status, 200, "{body}");
        let poll = farm.until("triaging", true).await;
        assert_eq!(poll["plots"], serde_json::json!([TRIAGED]));
        assert_eq!(farm.host.tracker_writes(), start_writes);
        let (status, body) = farm.plant().await;
        assert_eq!(status, 409, "{body}");
        assert_eq!(
            busy_farmhands(&farm.host).await,
            TriageFarm::farmhand(false),
            "a refused Plant takes no farmhand"
        );

        wait_for(|| farm.host.calls("stdin").len() == 1).await;
        let agent = &farm.host.calls("claude")[0];
        let worktree = Path::new(agent["cwd"].as_str().unwrap());
        assert!(worktree.starts_with(farm.data.path().canonicalize().unwrap()));
        assert_eq!(
            git(worktree, &["rev-parse", "HEAD"]),
            git(farm.remote.path(), &["rev-parse", "main"])
        );

        farm.host.script(&triage_scenario(
            facts(&["ready-for-agent"], &["kurokeita"]),
            &[],
            claude,
        ));
        std::fs::write(&until, "").unwrap();
        let poll = farm.until("ready-for-agent", false).await;

        assert_eq!(poll["plots"], serde_json::json!([null]));
        assert_eq!(busy_farmhands(&farm.host).await, serde_json::json!([]));
        assert_eq!(farm.worktrees(), 0);
        assert!(!worktree.exists());
        assert_eq!(farm.host.tracker_writes(), start_writes, "the claim stays");
        assert_eq!(farm.host.calls("claude").len(), 1, "no working run follows");
    }
}

#[tokio::test]
async fn the_agent_gets_the_spec_s_command_and_prompt() {
    let scenario = triage_scenario(facts(&[], &[]), &[CLAIM, RELEASE], serde_json::json!({}));
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;
    wait_for(|| farm.run_file("agent-1.outcome.json").exists()).await;

    let spawn = &farm.host.calls("claude")[0];
    assert_eq!(
        spawn["nested"],
        serde_json::Value::Null,
        "CLAUDECODE is gone"
    );
    let args: Vec<&str> = spawn["claude"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap())
        .collect();
    let value = |flag: &str| args[args.iter().position(|a| *a == flag).unwrap() + 1];
    assert_eq!(args[0], "-p");
    for flag in [
        "--verbose",
        "--include-partial-messages",
        "--replay-user-messages",
    ] {
        assert!(args.contains(&flag), "{flag}");
    }
    assert_eq!(value("--input-format"), "stream-json");
    assert_eq!(value("--output-format"), "stream-json");
    assert_eq!(value("--permission-prompt-tool"), "stdio");
    assert_eq!(value("--permission-mode"), "auto");
    let settings: serde_json::Value = serde_json::from_str(value("--settings")).unwrap();
    assert_eq!(
        settings,
        serde_json::json!({"outputStyle": "Explanatory", "showThinkingSummaries": true})
    );
    assert_eq!(value("--model"), "opus");
    assert_eq!(value("--session-id").len(), 36);
    assert!(!args.contains(&"--effort"));
    for denied in [
        "Edit",
        "Write",
        "Bash(gh pr merge *)",
        "Bash(gh issue close *)",
        "Bash(git push *--force*)",
        "Bash(git push *)",
        "Bash(git push *--delete*)",
        "Bash(gh api *resolveReviewThread*)",
        "Bash(gh pr ready *)",
    ] {
        assert!(args.contains(&denied), "{denied}");
    }

    let stdin = farm.host.calls("stdin");
    let prompt = stdin[0]["stdin"]["message"]["content"].as_str().unwrap();
    assert!(
        prompt.starts_with(
            "/mattpocock-skills:triage Triage issue #41 of kurokeita/agents_farm \
             (https://github.com/kurokeita/agents_farm/issues/41)"
        ),
        "{prompt}"
    );
    assert!(
        prompt.contains("The run start already approved this run's branch, commits and push."),
        "{prompt}"
    );
    assert!(prompt.contains("AskUserQuestion"), "{prompt}");

    let log = std::fs::read_to_string(farm.run_file("agent-1.jsonl")).unwrap();
    let recording = std::fs::read_to_string(CLAUDE_RECORDING).unwrap();
    let asked = 1;
    assert_eq!(log.lines().count(), recording.lines().count() - asked);
    assert_eq!(log.lines().next(), recording.lines().next());
    let outcome = std::fs::read_to_string(farm.run_file("agent-1.outcome.json")).unwrap();
    let outcome: serde_json::Value = serde_json::from_str(&outcome).unwrap();
    assert_eq!(outcome["status"], "blocked");
    assert!(outcome["summary"].as_str().unwrap().starts_with("Dry run"));
}

#[tokio::test]
async fn a_failed_run_start_write_starts_no_run_and_undoes_the_claim() {
    for (writes, attempted) in [
        (vec![], vec![CLAIM]),
        (
            vec![CLAIM, RELEASE],
            vec![CLAIM, "--remove-label ready-for-human", RELEASE],
        ),
    ] {
        let seed = facts(&["ready-for-human"], &[]);
        let farm = TriageFarm::start(&triage_scenario(seed, &writes, serde_json::json!({}))).await;

        let (status, body) = farm.plant().await;

        assert_eq!(status, 502, "{body}");
        assert!(body["error"].as_str().unwrap().contains("unscripted call"));
        let poll = farm.until("ready-for-human", false).await;
        assert_eq!(poll["plots"], serde_json::json!([null]));
        assert_eq!(farm.host.tracker_writes(), attempted);
        assert_eq!(busy_farmhands(&farm.host).await, serde_json::json!([]));
        assert_eq!(farm.worktrees(), 0);
        assert!(farm.host.calls("claude").is_empty());
    }
}

#[tokio::test]
async fn a_triage_with_no_ready_tag_releases_only_the_claim_the_run_made() {
    for (assignees, writes) in [(vec![], vec![CLAIM, RELEASE]), (vec!["kurokeita"], vec![])] {
        let seed = facts(&["needs-info"], &assignees);
        let claude = serde_json::json!({"result": done()});
        let farm = TriageFarm::start(&triage_scenario(seed, &writes, claude)).await;

        let (status, body) = farm.plant().await;

        assert_eq!(status, 200, "{body}");
        farm.until("needs-info", false).await;
        assert_eq!(farm.host.tracker_writes(), writes);
        assert_eq!(farm.worktrees(), 0);
    }
}

#[tokio::test]
async fn a_stage_that_does_not_end_done_pauses_the_run() {
    for claude in [
        serde_json::json!({}),
        serde_json::json!({"result": {"structured_output": {"status": "failed", "summary": "x"}}}),
        serde_json::json!({"result": {"structured_output": null}}),
        serde_json::json!({"result": {"is_error": true}}),
        serde_json::json!({"result": null, "exit": 1}),
    ] {
        let scenario = triage_scenario(facts(&[], &[]), &[CLAIM, RELEASE], claude.clone());
        let farm = TriageFarm::start(&scenario).await;
        let mut stream = reqwest::get(format!("{}/api/events", farm.host.base))
            .await
            .unwrap();

        farm.plant().await;

        read_to_stage_end(&mut stream).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        farm.until("triaging", true).await;
        assert_eq!(
            farm.host.tracker_writes(),
            [CLAIM],
            "the claim holds: {claude}"
        );
        assert_eq!(farm.worktrees(), 1, "the worktree stays: {claude}");
        assert_eq!(farm.plant().await.0, 409);

        drop(farm.host);
        let restarted = Host::start(farm.data.path());
        assert_eq!(
            busy_farmhands(&restarted).await,
            TriageFarm::farmhand(true),
            "a paused run keeps its farmhand across a restart: {claude}"
        );
    }
}

#[tokio::test]
async fn agent_events_reach_the_event_stream() {
    let claude = serde_json::json!({"result": done()});
    let scenario = triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    let farm = TriageFarm::start(&scenario).await;
    let mut stream = reqwest::get(format!("{}/api/events", farm.host.base))
        .await
        .unwrap();

    farm.plant().await;

    let events: Vec<serde_json::Value> = read_to_stage_end(&mut stream)
        .await
        .split("\n\n")
        .filter_map(|block| block.strip_prefix("event: agent\ndata: "))
        .filter_map(|data| serde_json::from_str(data).ok())
        .collect();
    assert_eq!(
        (
            &events[0]["project"],
            &events[0]["workItem"],
            &events[0]["run"],
            &events[0]["stage"]
        ),
        (&1.into(), &TRIAGED.into(), &1.into(), &"triage".into())
    );
    let mut types: Vec<&str> = events
        .iter()
        .map(|e| e["event"]["type"].as_str().unwrap())
        .collect();
    assert_eq!(types.first(), Some(&"stage-start"));
    assert_eq!(types.last(), Some(&"stage-end"));
    types.sort_unstable();
    types.dedup();
    assert_eq!(
        types,
        [
            "activity",
            "message",
            "stage-end",
            "stage-start",
            "tool-call",
            "tool-result"
        ]
    );
}

#[tokio::test]
async fn plant_refuses_what_triage_cannot_take() {
    for seed in [
        facts(&["ready-for-agent"], &[]),
        facts(&[], &["someone"]),
        facts(&["needs-info"], &["someone"]),
        serde_json::json!({"state": "CLOSED", "stateReason": "COMPLETED"}),
    ] {
        let farm = TriageFarm::start(&triage_scenario(seed, &[], serde_json::json!({}))).await;
        let (status, body) = farm.plant().await;
        assert_eq!(status, 409, "{body}");
        assert!(farm.host.tracker_writes().is_empty());
        assert_eq!(farm.worktrees(), 0);
    }
}

#[tokio::test]
async fn plant_refuses_a_request_another_site_can_send() {
    let farm = TriageFarm::start(&triage_scenario(
        facts(&[], &[]),
        &[CLAIM],
        serde_json::json!({}),
    ))
    .await;
    let path = format!("/api/projects/1/work-items/{TRIAGED}/triage");
    let res = reqwest::Client::new()
        .post(format!("{}{path}", farm.host.base))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status().as_u16(), 415);
    assert!(farm.host.tracker_writes().is_empty());
}

#[tokio::test]
async fn a_claim_that_cannot_be_released_pauses_the_run() {
    let claude = serde_json::json!({"result": done()});
    let farm = TriageFarm::start(&triage_scenario(facts(&[], &[]), &[CLAIM], claude)).await;

    assert_eq!(farm.plant().await.0, 200);

    wait_for(|| farm.host.tracker_writes() == [CLAIM, RELEASE]).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    farm.until("triaging", true).await;
    assert_eq!(farm.worktrees(), 1);
}

#[tokio::test]
async fn plant_replaces_a_leftover_worktree() {
    for registered in [true, false] {
        let claude = serde_json::json!({"result": done()});
        let scenario = triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
        let farm = TriageFarm::start(&scenario).await;
        let left = farm
            .data
            .path()
            .join(format!("worktrees/triage-1-{TRIAGED}"));
        if registered {
            let path = left.to_str().unwrap();
            git(farm.clone.path(), &["worktree", "add", "--detach", path]);
            std::fs::remove_dir_all(&left).unwrap();
        } else {
            std::fs::create_dir_all(left.join("junk")).unwrap();
        }

        let (status, body) = farm.plant().await;

        assert_eq!(status, 200, "{body}");
        farm.until("needs-info", false).await;
    }
}

async fn transcript(host: &Host) -> (u16, serde_json::Value) {
    let res = reqwest::get(format!("{}/api/agents/1/transcript", host.base))
        .await
        .unwrap();
    (res.status().as_u16(), res.json().await.unwrap())
}

fn lines_and_events(from: &[serde_json::Value]) -> Vec<(u64, serde_json::Value)> {
    from.iter()
        .filter(|e| e["event"]["type"] != "activity")
        .map(|e| (e["line"].as_u64().unwrap(), e["event"].clone()))
        .collect()
}

#[tokio::test]
async fn a_transcript_opened_late_holds_what_the_stream_carried() {
    let claude = serde_json::json!({"result": done()});
    let scenario = triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    let farm = TriageFarm::start(&scenario).await;
    assert_eq!(transcript(&farm.host).await.0, 404);
    let mut stream = reqwest::get(format!("{}/api/events", farm.host.base))
        .await
        .unwrap();
    farm.plant().await;
    let live: Vec<serde_json::Value> = read_to_stage_end(&mut stream)
        .await
        .split("\n\n")
        .filter_map(|block| block.strip_prefix("event: agent\ndata: "))
        .map(|data| serde_json::from_str(data).unwrap())
        .collect();

    let (status, loaded) = transcript(&farm.host).await;

    assert_eq!(status, 200, "{loaded}");
    let events = loaded["events"].as_array().unwrap();
    assert_eq!(events[0]["event"]["type"], "stage-start");
    assert_eq!(events.last().unwrap()["event"]["outcome"]["status"], "done");
    assert_eq!(lines_and_events(events), lines_and_events(&live));
    assert!(loaded["lastEventAt"].as_u64().unwrap() > 1_700_000_000_000);

    farm.until("needs-info", false).await;
    assert_eq!(farm.plant().await.0, 200);
    farm.until("needs-info", false).await;
    let second = reqwest::get(format!("{}/api/agents/2/transcript", farm.host.base));
    let second: serde_json::Value = second.await.unwrap().json().await.unwrap();
    let run = |id: i64, last_event_at: &serde_json::Value| {
        serde_json::json!({"id": id, "stage": "triage", "state": "finished", "agent": id,
            "lastEventAt": last_event_at})
    };
    let runs = serde_json::json!({TRIAGED.to_string():
        [run(2, &second["lastEventAt"]), run(1, &loaded["lastEventAt"])]});
    let poll = farm.until("needs-info", false).await;
    assert_eq!(poll["runs"], runs, "newest first");
    let offline = Host::start(farm.data.path());
    let poll = poll_until(&offline, |p| p["status"] == "failed").await;
    assert!(poll["workItems"].is_null());
    assert_eq!(poll["runs"], runs, "stored runs show without the tracker");

    std::fs::remove_file(farm.run_file("agent-1.jsonl")).unwrap();
    assert_eq!(transcript(&farm.host).await.0, 410);
}

#[tokio::test]
async fn a_transcript_loaded_mid_message_keeps_only_the_tokens_of_the_open_message() {
    let folder = tempfile::tempdir().unwrap();
    let (replay, until) = (folder.path().join("replay"), folder.path().join("go"));
    let token = |text: &str| {
        serde_json::json!({"type": "stream_event", "event": {
            "type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}})
    };
    let lines = [
        token("Hel"),
        token("lo"),
        serde_json::json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "Hello"}]}}),
        token("Next"),
        serde_json::json!({"type": "result", "subtype": "success"}),
    ];
    std::fs::write(&replay, lines.map(|l| l.to_string()).join("\n")).unwrap();
    let claude = serde_json::json!({"replay": replay, "result": done(), "until": until});
    let scenario = triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;
    wait_for(|| {
        std::fs::read_to_string(farm.run_file("agent-1.jsonl"))
            .is_ok_and(|log| log.contains("Next") && log.ends_with('\n'))
    })
    .await;

    let (_, loaded) = transcript(&farm.host).await;

    assert_eq!(
        loaded["events"],
        serde_json::json!([
            {"line": 0, "event": {"type": "stage-start"}},
            {"line": 3, "event": {"type": "message", "role": "assistant", "text": "Hello"}},
            {"line": 4, "event": {"type": "text", "text": "Next"}},
        ])
    );
    std::fs::write(&until, "").unwrap();
    farm.until("needs-info", false).await;
}

#[tokio::test]
async fn a_failed_stage_still_ends_in_its_transcript() {
    let claude = serde_json::json!({"result": null, "exit": 1});
    let scenario = triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;
    wait_for(|| farm.run_file("agent-1.outcome.json").exists()).await;

    let (_, loaded) = transcript(&farm.host).await;

    let end = &loaded["events"].as_array().unwrap().last().unwrap()["event"];
    assert_eq!(end["type"], "stage-end");
    assert_eq!(end["outcome"]["status"], "failed");
}

#[tokio::test]
async fn refresh_rereads_one_work_item_outside_the_polls() {
    let host_data = tempfile::tempdir().unwrap();
    let scenario = |facts, polls: i32| {
        let mut scenario = triage_scenario(facts, &[], serde_json::json!({}));
        scenario["gh"][0]["exit"] = polls.into();
        scenario
    };
    let host = Host::start_with(host_data.path(), scenario(facts(&[], &[]), 0));
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;
    // Every poll fails from here on, so only Refresh can bring the new facts.
    let mut changed = facts(&["needs-info"], &[]);
    let body = "**As is** <script>alert(1)</script>";
    changed["body"] = body.into();
    host.script(&scenario(changed, 1));
    poll_until(&host, |p| p["status"] == "failed").await;

    let refresh = |number: u64| {
        let path = format!("/api/projects/1/work-items/{number}/refresh");
        let host = &host;
        async move { send(reqwest::Method::POST, host, &path, &serde_json::json!({})).await }
    };
    let (status, answer) = refresh(TRIAGED).await;

    assert_eq!(status, 200, "{answer}");
    let poll = poll_until(&host, |p| {
        item(p, TRIAGED).unwrap()["state"] == "needs-info"
    })
    .await;
    assert_eq!(item(&poll, TRIAGED).unwrap()["body"], body);
    assert_eq!(poll["status"], "failed", "the stale mark is the poll's");

    let (status, answer) = refresh(1).await;
    assert_eq!(status, 502);
    assert!(answer["error"].as_str().unwrap().contains("unscripted"));
}
