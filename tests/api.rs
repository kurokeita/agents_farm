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

    /// Starts the host with the fake `gh` first on PATH, replaying `scenario`.
    fn start_with(data_dir: &Path, scenario: serde_json::Value) -> Host {
        let fakes = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(
            concat!(env!("CARGO_MANIFEST_DIR"), "/fakes/gh"),
            fakes.path().join("gh"),
        )
        .unwrap();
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
                  "-f", "name=agents_farm", "-f", query],
         "stdout": if exit == 0 { issues } else { "" },
         "stderr": if exit == 0 { "" } else { "gh: HTTP 401: Bad credentials" }, "exit": exit},
        {"args": ["issue", "list", "--repo", repo, "--state", "all", "--limit", "1", "--json", "number"],
         "stdout": "[]"},
        {"args": ["repo", "view", repo, "--json", "nameWithOwner"], "stdout": "{}"},
    ]})
}

async fn poll_until(host: &Host, done: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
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
            let poll = snapshot["farm"]["polls"]
                .as_object()
                .and_then(|p| p.values().next().cloned());
            if let Some(poll) = poll.filter(|p| done(p)) {
                return poll;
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
