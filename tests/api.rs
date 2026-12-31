use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

const GRACE: Duration = Duration::from_secs(1);

fn real_fake(name: &str) -> PathBuf {
    match name {
        "gh" => env!("CARGO_BIN_EXE_fake_gh").into(),
        "az" => env!("CARGO_BIN_EXE_fake_az").into(),
        "claude" => env!("CARGO_BIN_EXE_fake_claude").into(),
        _ => Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("fakes")
            .join(name),
    }
}

struct Host {
    child: Child,
    base: String,
    fakes: tempfile::TempDir,
    errors: Arc<Mutex<String>>,
}

impl Host {
    fn start(data_dir: &Path) -> Host {
        Host::start_with(data_dir, json!({}))
    }

    /// Starts the host with the fakes first on PATH, replaying `scenario`.
    fn start_with(data_dir: &Path, scenario: Value) -> Host {
        Host::start_polling(data_dir, scenario, 100)
    }

    fn start_polling(data_dir: &Path, scenario: Value, poll_interval_ms: u64) -> Host {
        Host::start_with_most(data_dir, scenario, poll_interval_ms, 24)
    }

    fn start_with_most(
        data_dir: &Path,
        scenario: Value,
        poll_interval_ms: u64,
        max_farmhands: u64,
    ) -> Host {
        let poll_interval = ("AGENTS_FARM_POLL_INTERVAL_MS", poll_interval_ms);
        let most = ("AGENTS_FARM_MAX_FARMHANDS", max_farmhands);
        Host::start_with_env(data_dir, scenario, &[poll_interval, most])
    }

    fn start_with_env(data_dir: &Path, scenario: Value, overrides: &[(&str, u64)]) -> Host {
        let fakes = tempfile::tempdir().unwrap();
        for fake in ["gh", "az", "claude"] {
            std::os::unix::fs::symlink(real_fake(fake), fakes.path().join(fake)).unwrap();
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
            .env("AGENTS_FARM_GRACE_MS", GRACE.as_millis().to_string())
            .env("AGENTS_FARM_ENV_FILE", fakes.path().join(".env"))
            .envs(
                overrides
                    .iter()
                    .map(|(name, value)| (name, value.to_string())),
            )
            .env("CLAUDECODE", "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start host");
        // Printed again from here, the host's errors show only under a test that fails.
        let lines = BufReader::new(child.stderr.take().unwrap()).lines();
        let errors = Arc::new(Mutex::new(String::new()));
        let log = errors.clone();
        std::thread::spawn(move || {
            for line in lines.map_while(Result::ok) {
                eprintln!("{line}");
                *log.lock().unwrap() += &(line + "\n");
            }
        });
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let base = line
            .trim()
            .strip_prefix("listening on ")
            .unwrap_or_else(|| panic!("unexpected first line: {line:?}"))
            .to_string();
        Host {
            child,
            base,
            fakes,
            errors,
        }
    }

    /// The fake rereads its scenario on every call; a rename swaps it in whole.
    fn script(&self, scenario: &Value) {
        let next = self.fakes.path().join("next.json");
        std::fs::write(&next, scenario.to_string()).unwrap();
        std::fs::rename(next, self.fakes.path().join("scenario.json")).unwrap();
    }

    /// What the fakes recorded under `key`: `gh` writes, `claude` spawns or its `stdin` lines.
    fn calls(&self, key: &str) -> Vec<Value> {
        let log =
            std::fs::read_to_string(self.fakes.path().join("calls.jsonl")).unwrap_or_default();
        // A fake can be in the middle of its last line.
        let (whole, _) = log.rsplit_once('\n').unwrap_or_default();
        whole
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).unwrap())
            .filter(|call| call.get(key).is_some())
            .collect()
    }

    /// The arguments of each `gh issue edit` after the repo.
    fn tracker_writes(&self) -> Vec<String> {
        self.calls("gh")
            .iter()
            .filter(|call| call["gh"][1] == "edit")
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

/// Decodes whole events only, since a chunk can end inside a character.
struct EventStream {
    res: reqwest::Response,
    buf: Vec<u8>,
}

impl EventStream {
    async fn open(host: &Host) -> EventStream {
        let res = reqwest::get(format!("{}/api/events", host.base))
            .await
            .unwrap();
        EventStream { res, buf: vec![] }
    }

    async fn next(&mut self) -> (String, String) {
        loop {
            if let Some(end) = self.buf.windows(2).position(|w| w == b"\n\n") {
                let block = self.buf.drain(..end + 2).collect();
                let block = String::from_utf8(block).unwrap();
                let (name, data) = block.split_once('\n').unwrap();
                let name = name.strip_prefix("event: ").unwrap();
                let data = data
                    .strip_prefix("data: ")
                    .unwrap_or_else(|| panic!("a browser drops {name:?}, which has no data line"));
                return (name.into(), data.trim_end().into());
            }
            let chunk = self.res.chunk().await.unwrap().expect("stream ended");
            self.buf.extend_from_slice(&chunk);
        }
    }

    async fn find<T>(&mut self, mut pick: impl FnMut(&str, &str) -> Option<T>) -> T {
        let reading = async {
            loop {
                let (name, data) = self.next().await;
                if let Some(found) = pick(&name, &data) {
                    return found;
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(30), reading)
            .await
            .expect("no matching event")
    }

    async fn snapshot_until(&mut self, done: impl Fn(&Value) -> bool) -> Value {
        self.find(|name, data| {
            let snapshot = (name == "snapshot").then(|| serde_json::from_str(data).unwrap());
            snapshot.filter(&done)
        })
        .await
    }
}

#[tokio::test]
async fn stream_starts_with_snapshot_then_heartbeats() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());

    let mut stream = EventStream::open(&host).await;

    assert_eq!(stream.res.status(), 200);
    assert_eq!(stream.res.headers()["content-type"], "text/event-stream");
    assert_eq!(stream.res.headers()["x-accel-buffering"], "no");
    let mut events = vec![];
    stream
        .find(|name, data| {
            events.push((name.to_string(), data.to_string()));
            (events.len() == 2).then_some(())
        })
        .await;
    assert_eq!(events[0].0, "snapshot");
    let snapshot: Value = serde_json::from_str(&events[0].1).unwrap();
    assert_eq!(
        snapshot,
        json!({
            "farm": {
                "projects": [],
                "polls": {},
                "farmhands": {"limit": 12, "busy": []},
            },
            "inbox": [],
            "trackerWrites": true,
            "runDefaults": starting_defaults(),
            "maxFarmhands": 24,
            "tabTitlePrefix": "Agents Farm",
            "hideOthers": false,
            "filters": {},
        })
    );
    assert_eq!(events[1].0, "heartbeat");
}

fn starting_defaults() -> Value {
    json!({
        "reviewerCount": 3,
        "browserChecks": false,
        "judging": {"model": "opus", "effort": null},
        "doing": {"model": "sonnet", "effort": null},
    })
}

fn run_settings() -> Value {
    let mut settings = starting_defaults();
    settings["reviewerCount"] = 0.into();
    settings["instructionFiles"] = json!([]);
    settings
}

#[tokio::test]
async fn the_run_defaults_are_one_set_for_the_factory_and_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let save = async |body: &Value| {
        let sent = reqwest::Client::new()
            .put(format!("{}/api/run-defaults", host.base))
            .json(body);
        sent.send().await.unwrap().status().as_u16()
    };
    let stored = async |host: &Host| snapshot_until(host, |_| true).await["runDefaults"].clone();
    assert_eq!(stored(&host).await, starting_defaults());

    for (field, refused) in [
        ("reviewerCount", json!(6)),
        ("reviewerCount", json!(-1)),
        ("judging", json!({"model": "gpt", "effort": null})),
        ("doing", json!({"model": "opus", "effort": "extreme"})),
    ] {
        let mut body = starting_defaults();
        body[field] = refused;
        let status = save(&body).await;
        assert!((400..500).contains(&status), "{status} for {body}");
    }
    assert_eq!(stored(&host).await, starting_defaults());

    let mut stream = EventStream::open(&host).await;
    let changed = json!({
        "reviewerCount": 0,
        "browserChecks": true,
        "judging": {"model": "fable", "effort": "max"},
        "doing": {"model": "haiku", "effort": null},
    });
    assert_eq!(save(&changed).await, 200);
    stream
        .find(|name, data| {
            let snapshot = (name == "snapshot").then(|| serde_json::from_str::<Value>(data))?;
            (snapshot.unwrap()["runDefaults"] == changed).then_some(())
        })
        .await;
    drop(host);
    assert_eq!(stored(&Host::start(dir.path())).await, changed);
}

#[tokio::test]
async fn the_tab_title_prefix_reaches_open_streams_and_survives_a_restart_until_it_is_blank() {
    let dir = tempfile::tempdir().unwrap();
    let mut host = Host::start(dir.path());
    for (sent, shown) in [("  My Farm ", "My Farm"), (" \t", "Agents Farm")] {
        let mut stream = EventStream::open(&host).await;
        let path = "/api/tab-title-prefix";
        let body = json!({"tabTitlePrefix": sent});
        let answer = send(reqwest::Method::PUT, &host, path, &body).await;
        assert_eq!(answer, (200, json!({"tabTitlePrefix": shown})));
        let is_shown = |snapshot: &Value| snapshot["tabTitlePrefix"] == shown;
        stream
            .find(|name, data| {
                let snapshot = (name == "snapshot").then(|| serde_json::from_str(data))?;
                is_shown(&snapshot.unwrap()).then_some(())
            })
            .await;
        drop(host);
        host = Host::start(dir.path());
        assert!(is_shown(&snapshot_until(&host, |_| true).await));
    }
}

#[tokio::test]
async fn hide_others_reaches_open_streams_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let mut stream = EventStream::open(&host).await;
    // It ends on true, since false is also what a lost row reads as.
    for hide in [true, false, true] {
        let body = json!({"hideOthers": hide});
        let answer = send(reqwest::Method::PUT, &host, "/api/hide-others", &body).await;
        assert_eq!(answer, (200, json!({})));
        stream.snapshot_until(|s| s["hideOthers"] == hide).await;
    }
    drop(host);

    let restarted = Host::start(dir.path());
    let snapshot = snapshot_until(&restarted, |_| true).await;
    assert_eq!(snapshot["hideOthers"], true);
}

#[tokio::test]
async fn the_farmhand_limit_stays_in_its_range_and_survives_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let limits = |s: &Value| {
        let limit = s["farm"]["farmhands"]["limit"].as_u64().unwrap();
        (limit, s["maxFarmhands"].as_u64().unwrap())
    };
    for refused in [json!(-1), json!(0), json!(1.5), json!(25)] {
        let (status, body) = save_limit(&host, refused).await;
        let range = "The farmhand limit is a whole number from 1 to 24";
        assert_eq!((status, body), (400, json!({ "error": range })));
    }
    let mut stream = EventStream::open(&host).await;
    for limit in [1, 24] {
        assert_eq!(save_limit(&host, json!(limit)).await, (200, json!({})));
        stream.snapshot_until(|s| limits(s) == (limit, 24)).await;
    }
    drop(host);

    let host = Host::start_with_most(dir.path(), json!({}), 100, 30);
    assert_eq!(limits(&snapshot_until(&host, |_| true).await), (24, 30));
    assert_eq!(save_limit(&host, json!(30)).await.0, 200);
    drop(host);

    let host = Host::start_with_most(dir.path(), json!({}), 100, 2);
    assert_eq!(limits(&snapshot_until(&host, |_| true).await), (2, 2));
    assert_eq!(save_limit(&host, json!(3)).await.0, 400);
}

async fn save_filter(host: &Host, project: i64, panel: &str, filter: &Value) -> u16 {
    let sent = reqwest::Client::new()
        .put(format!(
            "{}/api/projects/{project}/filters/{panel}",
            host.base
        ))
        .json(filter);
    sent.send().await.unwrap().status().as_u16()
}

#[tokio::test]
async fn the_filters_of_both_panels_are_saved_apart_and_survive_a_restart() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 0));
    let _clone = add_this_repo(&host).await;
    let of_seeds = json!({"tags": ["ui", "bug"], "match": "and", "id": "4"});
    let of_done = json!({"tags": [], "match": "or", "id": "12"});

    let mut stream = EventStream::open(&host).await;
    assert_eq!(save_filter(&host, 1, "seed-bag", &of_done).await, 200);
    assert_eq!(save_filter(&host, 1, "seed-bag", &of_seeds).await, 200);
    assert_eq!(save_filter(&host, 1, "warehouse", &of_done).await, 200);

    let saved = json!({"1": {"seed-bag": of_seeds, "warehouse": of_done}});
    stream.snapshot_until(|s| s["filters"] == saved).await;
    let neither = json!({"tags": [], "match": "xor", "id": ""});
    for (project, panel, filter, status) in [
        (1, "plots", &of_done, 400),
        (1, "warehouse", &neither, 422),
        (2, "warehouse", &of_done, 404),
    ] {
        assert_eq!(save_filter(&host, project, panel, filter).await, status);
    }
    drop(host);

    let restarted = Host::start(data.path());
    assert_eq!(snapshot_until(&restarted, |_| true).await["filters"], saved);
}

#[tokio::test]
async fn an_open_stream_hears_when_tracker_writes_switch() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let mut stream = EventStream::open(&host).await;

    for (value, on) in [("off", false), ("on", true)] {
        let line = format!("AGENTS_FARM_TRACKER_WRITES={value}\n");
        std::fs::write(host.fakes.path().join(".env"), line).unwrap();
        stream
            .find(|name, data| {
                let snapshot = (name == "snapshot").then(|| serde_json::from_str::<Value>(data))?;
                (snapshot.unwrap()["trackerWrites"] == on).then_some(())
            })
            .await;
    }
}

#[tokio::test]
async fn no_open_stream_is_left_with_tracker_writes_off_after_a_quick_off_and_on() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let mut stream = EventStream::open(&host).await;
    let switch = |value: &str| {
        let line = format!("AGENTS_FARM_TRACKER_WRITES={value}\n");
        std::fs::write(host.fakes.path().join(".env"), line).unwrap();
    };

    switch("off");
    let hide = json!({"hideOthers": true});
    send(reqwest::Method::PUT, &host, "/api/hide-others", &hide).await;
    let snapshot = stream.snapshot_until(|s| s["hideOthers"] == true).await;
    switch("on");

    let mut told = snapshot["trackerWrites"].clone();
    // Three times as long as the host takes to look at the switch again.
    let rest = stream.find(|name, data| {
        if name == "snapshot" {
            told = serde_json::from_str::<Value>(data).unwrap()["trackerWrites"].clone();
        }
        None::<()>
    });
    let _ = tokio::time::timeout(Duration::from_secs(3), rest).await;
    assert_eq!(told, true);
}

#[tokio::test]
async fn two_instances_keep_their_own_sqlite_files() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let host_a = Host::start(a.path());
    let host_b = Host::start(b.path());

    assert_ne!(host_a.base, host_b.base);
    assert!(a.path().join("agents_farm.sqlite").is_file());
    assert!(b.path().join("agents_farm.sqlite").is_file());
    snapshot_until(&host_b, |_| true).await;
    snapshot_until(&host_a, |_| true).await;
}

#[tokio::test]
async fn a_request_under_another_host_name_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let res = reqwest::Client::new()
        .get(format!("{}/api/events", host.base))
        .header("Host", "rebound.example:4510")
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 403);
}

#[tokio::test]
async fn a_call_from_a_page_of_another_site_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let own = host.base.as_str();
    let port = own.rsplit_once(':').unwrap().1;
    let other_name = format!("http://localhost:{port}");
    let cases: [(&[(&str, &str)], u16); 13] = [
        (&[("Sec-Fetch-Site", "same-origin")], 200),
        (&[("Sec-Fetch-Site", "none")], 200),
        (&[("Sec-Fetch-Site", "cross-site")], 403),
        (&[("Sec-Fetch-Site", "same-site")], 403),
        (&[("Sec-Fetch-Site", "")], 403),
        // The Vite proxy sends its own name and port as Origin and the factory's as Host.
        (
            &[
                ("Sec-Fetch-Site", "same-origin"),
                ("Origin", "http://localhost:5433"),
            ],
            200,
        ),
        (&[("Sec-Fetch-Site", "cross-site"), ("Origin", own)], 403),
        (&[("Origin", own)], 200),
        (&[("Origin", &other_name)], 403),
        (&[("Origin", "http://127.0.0.1:1")], 403),
        (&[("Origin", "http://127.0.0.1")], 403),
        (&[("Origin", "null")], 403),
        (&[], 200),
    ];
    for (headers, status) in cases {
        let mut request = reqwest::Client::new().get(format!("{own}/api/events"));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let res = request.send().await.unwrap();
        assert_eq!(res.status(), status, "{headers:?}");
    }
}

#[tokio::test]
async fn every_response_forbids_a_frame_and_allows_no_other_origin() {
    let dir = tempfile::tempdir().unwrap();
    let host = Host::start(dir.path());
    let (get, options) = (reqwest::Method::GET, reqwest::Method::OPTIONS);
    let from_another_site = ("Sec-Fetch-Site", "cross-site");
    let cases = [
        // The page is a 404 while no bundle is built.
        (&get, "/", from_another_site, None),
        (&get, "/api/events", ("Accept", "*/*"), Some(200)),
        (&get, "/api/nope", ("Accept", "*/*"), Some(404)),
        (&get, "/api/nope", from_another_site, Some(403)),
        (&get, "/api/events", from_another_site, Some(403)),
        (&get, "/", ("Host", "rebound.example"), Some(403)),
        (&options, "/api/runs/1/stop", from_another_site, Some(403)),
        (&options, "/api/runs/1/stop", ("Accept", "*/*"), Some(405)),
    ];
    for (method, path, (name, value), status) in cases {
        let res = reqwest::Client::new()
            .request(method.clone(), format!("{}{path}", host.base))
            .header(name, value)
            .header("Access-Control-Request-Method", "POST")
            .send()
            .await
            .unwrap();
        let case = format!("{method} {path} {name}: {value}");
        match status {
            Some(status) => assert_eq!(res.status(), status, "{case}"),
            None => assert_ne!(res.status(), 403, "{case}"),
        }
        let headers = res.headers();
        let policy = headers.get("content-security-policy");
        assert_eq!(policy.unwrap(), "frame-ancestors 'none'", "{case}");
        let allowed =
            |name: &reqwest::header::HeaderName| name.as_str().starts_with("access-control-");
        assert!(!headers.keys().any(allowed), "{case}: {headers:?}");
    }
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

fn auth_scenario(tracker_exit: i32, repo_exit: i32) -> Value {
    json!({"gh": [
        {"args": ["issue", "list", "--repo", "acme/widgets", "--state", "all", "--limit", "1", "--json", "number"],
         "stdout": "[]",
         "stderr": if tracker_exit == 0 { "" } else { "HTTP 404: Not Found" }, "exit": tracker_exit},
        {"args": ["repo", "view", "acme/widgets", "--json", "nameWithOwner"], "stdout": "{}",
         "stderr": if repo_exit == 0 { "" } else { "no access to repo" }, "exit": repo_exit},
    ]})
}

/// A throwaway clone whose `origin` is `origin_url`. `None` leaves the clone without an origin.
fn clone_with_origin(origin_url: Option<&str>) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    if let Some(url) = origin_url {
        git(dir.path(), &["remote", "add", "origin", url]);
    }
    dir
}

fn project_body(clone: &Path, tracker_url: &str) -> Value {
    json!({
        "name": "Widgets", "tracker": "github", "trackerUrl": tracker_url,
        "clonePath": clone.to_str().unwrap(),
    })
}

async fn send(method: reqwest::Method, host: &Host, path: &str, body: &Value) -> (u16, Value) {
    let res = reqwest::Client::new()
        .request(method, format!("{}{path}", host.base))
        .json(body)
        .send()
        .await
        .unwrap();
    (res.status().as_u16(), res.json().await.unwrap())
}

async fn add_project(host: &Host, clone: &Path, tracker_url: &str) -> (u16, Value) {
    let body = project_body(clone, tracker_url);
    send(reqwest::Method::POST, host, "/api/projects", &body).await
}

async fn edit_project(host: &Host, id: i64, clone: &Path, tracker_url: &str) -> (u16, Value) {
    let path = format!("/api/projects/{id}");
    let body = project_body(clone, tracker_url);
    send(reqwest::Method::PUT, host, &path, &body).await
}

async fn projects(host: &Host) -> Value {
    snapshot_until(host, |_| true).await["farm"]["projects"].clone()
}

#[tokio::test]
async fn add_project_reads_origin_passes_auth_and_survives_restart() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("git@github.com:acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));

    let (status, body) = add_project(&host, clone.path(), "https://github.com/acme/widgets").await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"], Value::Null);
    let saved = &body["project"];
    assert_eq!(saved["name"], "Widgets");
    assert_eq!(saved["tracker"], "github");
    assert_eq!(saved["repoUrl"], "https://github.com/acme/widgets");
    assert_eq!(projects(&host).await, json!([saved]));
    drop(host);

    let restarted = Host::start(data.path());
    assert_eq!(projects(&restarted).await, json!([saved]));
}

#[tokio::test]
async fn nothing_is_written_into_the_clone() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let before = std::fs::read_dir(clone.path()).unwrap().count();

    add_project(&host, clone.path(), "https://github.com/acme/widgets/").await;

    assert_eq!(std::fs::read_dir(clone.path()).unwrap().count(), before);
}

#[tokio::test]
async fn an_origin_on_the_ssh_port_of_github_is_on_github() {
    let origin = "ssh://git@ssh.github.com:443/acme/widgets.git";
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some(origin)),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));

    let (status, body) = add_project(&host, clone.path(), "https://github.com/acme/widgets").await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"], Value::Null);
}

#[tokio::test]
async fn a_token_in_the_origin_remote_is_not_stored() {
    let origin = "https://x-access-token:s3cret@github.com/acme/widgets.git";
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some(origin)),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));

    let (status, body) = add_project(&host, clone.path(), "https://github.com/acme/widgets").await;

    assert_eq!(status, 200, "{body}");
    assert!(!body.to_string().contains("s3cret"), "{body}");
    let file = std::fs::read(data.path().join("agents_farm.sqlite")).unwrap();
    assert!(!file.windows(6).any(|bytes| bytes == b"s3cret"));
}

#[tokio::test]
async fn a_tracker_url_belongs_to_one_project() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let (status, body) = add_project(&host, clone.path(), "https://github.com/acme/widgets").await;
    assert_eq!(status, 200, "{body}");

    let again = "https://github.com/Acme/Widgets/";
    let (status, body) = add_project(&host, clone.path(), again).await;

    assert_eq!(status, 409, "{body}");
    assert_eq!(projects(&host).await.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn only_projects_of_two_repositories_read_one_scope() {
    type Body = fn(&Path) -> Value;
    let github: Body = |clone| project_body(clone, "https://github.com/acme/board");
    let azure: Body = |clone| azure_body(clone, &json!({}));
    for (body, repos, what) in [
        (github, "https://github.com/acme", "this Tracker URL"),
        (
            azure,
            "https://dev.azure.com/acme/agents-farm/_git",
            "work items under this area path",
        ),
    ] {
        let data = tempfile::tempdir().unwrap();
        let host = Host::start(data.path());
        let save = async |method: reqwest::Method, path: &str, repo: &str| {
            let clone = clone_with_origin(Some(&format!("{repos}/{repo}")));
            send(method, &host, path, &body(clone.path())).await
        };
        let add = async |repo: &str| save(reqwest::Method::POST, "/api/projects", repo).await;
        for repo in ["api", "web"] {
            let (status, answer) = add(repo).await;
            assert_eq!(status, 200, "{repo}: {answer}");
        }
        let edit = save(reqwest::Method::PUT, "/api/projects/2", "api").await;
        for (status, answer) in [add("API").await, edit] {
            assert_eq!(status, 409, "{answer}");
            let refused = format!("The project Widgets already reads {what}");
            assert_eq!(answer["error"], refused);
        }
        assert_eq!(projects(&host).await.as_array().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn of_two_saves_at_once_only_one_gets_the_tracker_url() {
    let (data, gates) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    // One repository, spelled in two ways so that each auth check has its own gate.
    let origins = ["acme/one", "Acme/One"];
    let clones = origins.map(|repo| clone_with_origin(Some(&format!("https://github.com/{repo}"))));
    let opened = ["one", "two"].map(|name| gates.path().join(name));
    let asked = ["one.asked", "two.asked"].map(|name| gates.path().join(name));
    let checks = [0, 1].map(|n| {
        json!({"args": ["repo", "view", origins[n], "--json", "nameWithOwner"], "until": opened[n]})
    });
    let host = Host::start_with(data.path(), json!({"gh": checks}));
    // Neither auth check ends before both have begun.
    let at_once = async |method: reqwest::Method, paths: [&str; 2], tracker_url: &str| {
        for gate in opened.iter().chain(&asked) {
            let _ = std::fs::remove_file(gate);
        }
        let open = async {
            wait_for(|| asked.iter().all(|gate| gate.exists())).await;
            opened
                .iter()
                .for_each(|gate| std::fs::write(gate, "").unwrap());
        };
        let bodies = [0, 1].map(|n| project_body(clones[n].path(), tracker_url));
        let (one, two, ()) = tokio::join!(
            send(method.clone(), &host, paths[0], &bodies[0]),
            send(method.clone(), &host, paths[1], &bodies[1]),
            open
        );
        let refused = if one.0 == 200 { &two } else { &one };
        assert_eq!((one.0.min(two.0), refused.0), (200, 409), "{one:?} {two:?}");
        let error = refused.1["error"].as_str().unwrap();
        assert!(error.contains("already reads this Tracker URL"), "{error}");
    };

    let add = ["/api/projects"; 2];
    let widgets = "https://github.com/acme/widgets";
    at_once(reqwest::Method::POST, add, widgets).await;
    let gizmos = "https://github.com/acme/gizmos";
    let (status, body) = add_project(&host, clones[0].path(), gizmos).await;
    assert_eq!(status, 200, "{body}");
    let edit = ["/api/projects/1", "/api/projects/2"];
    at_once(
        reqwest::Method::PUT,
        edit,
        "https://github.com/acme/gadgets",
    )
    .await;
    assert_eq!(projects(&host).await.as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn edit_project_changes_the_saved_values() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let url = "https://github.com/acme/widgets";
    let (_, added) = add_project(&host, clone.path(), url).await;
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

    let url = "https://github.com/acme/widgets";
    let (status, _) = edit_project(&host, 99, clone.path(), url).await;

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

        let url = "https://github.com/acme/widgets";
        let (status, body) = add_project(&host, clone.path(), url).await;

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

    let (status, body) = add_project(&host, clone.path(), "https://github.com/acme/widgets").await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("gitlab.com"));
    assert_eq!(projects(&host).await, json!([]));
}

async fn folders(host: &Host, path: &str) -> (u16, Value) {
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
    std::os::unix::fs::symlink(root.path().join("alpha"), root.path().join("linked")).unwrap();
    let host = Host::start(data.path());
    let path = root.path().canonicalize().unwrap();

    let (status, body) = folders(&host, path.to_str().unwrap()).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["path"], path.to_str().unwrap());
    assert_eq!(body["parent"], path.parent().unwrap().to_str().unwrap());
    assert_eq!(body["folders"], json!(["alpha", "beta", "linked"]));
}

#[tokio::test]
async fn folder_listing_with_files_shows_hidden_entries_but_not_gits_own() {
    let (data, root) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for name in ["scripts", ".github", ".git"] {
        std::fs::create_dir(root.path().join(name)).unwrap();
    }
    for name in ["setup.sh", "AGENTS.md", ".rules"] {
        std::fs::write(root.path().join(name), "").unwrap();
    }
    std::os::unix::fs::symlink("AGENTS.md", root.path().join("CLAUDE.md")).unwrap();
    std::os::unix::fs::symlink("gone", root.path().join("broken")).unwrap();
    let host = Host::start(data.path());

    let res = reqwest::Client::new()
        .get(format!("{}/api/folders", host.base))
        .query(&[("path", root.path().to_str().unwrap()), ("files", "true")])
        .send()
        .await
        .unwrap();

    let body: Value = res.json().await.unwrap();
    assert_eq!(body["folders"], json!([".github", "scripts"]), "{body}");
    assert_eq!(
        body["files"],
        json!([".rules", "AGENTS.md", "CLAUDE.md", "setup.sh"])
    );
}

#[tokio::test]
async fn folder_listing_without_a_path_starts_at_home() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start(data.path());

    let res = reqwest::get(format!("{}/api/folders", host.base))
        .await
        .unwrap();

    assert_eq!(res.status(), 200);
    let body: Value = res.json().await.unwrap();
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

    let (status, body) = add_project(&host, clone.path(), "https://gitlab.com/acme/widgets").await;

    assert_eq!(status, 400);
    assert!(body["error"].as_str().unwrap().contains("github.com"));
    assert_eq!(projects(&host).await, json!([]));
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
        let (status, body) = add_project(&host, path, url).await;
        assert_eq!(status, 400, "{body}");
        assert!(body["error"].as_str().unwrap().contains("origin"), "{body}");
    }
    assert_eq!(projects(&host).await, json!([]));
}

#[tokio::test]
async fn a_folder_inside_a_clone_is_refused_with_the_root_to_choose() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let url = "https://github.com/acme/widgets";
    let others = tempfile::tempdir().unwrap();
    let [link, linked, bare] = ["link", "linked", "bare"].map(|name| others.path().join(name));
    std::os::unix::fs::symlink(clone.path(), &link).unwrap();
    git(clone.path(), &["commit", "-q", "--allow-empty", "-m", "a"]);
    let add = ["worktree", "add", "-q", linked.to_str().unwrap()];
    git(clone.path(), &add);
    let copy = ["clone", "-q", "--bare", ".", bare.to_str().unwrap()];
    git(clone.path(), &copy);
    git(&bare, &["remote", "set-url", "origin", url]);
    std::fs::create_dir(clone.path().join("app")).unwrap();
    let root = clone.path().canonicalize().unwrap();
    let refused = |(status, body): (u16, Value)| {
        assert_eq!(status, 400, "{body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.ends_with(root.to_str().unwrap()), "{body}");
    };

    for path in [clone.path().join("app"), link.join("app")] {
        refused(add_project(&host, &path, url).await);
    }
    assert_eq!(projects(&host).await, json!([]));

    let (status, body) = add_project(&host, clone.path(), url).await;
    assert_eq!(status, 200, "{body}");
    refused(edit_project(&host, 1, &clone.path().join("app"), url).await);
    for path in [link, linked, bare] {
        let (status, body) = edit_project(&host, 1, &path, url).await;
        assert_eq!(status, 200, "{body}");
    }
}

#[tokio::test]
async fn open_streams_get_a_fresh_snapshot_when_a_project_is_added() {
    let (data, clone) = (
        tempfile::tempdir().unwrap(),
        clone_with_origin(Some("https://github.com/acme/widgets.git")),
    );
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let mut stream = EventStream::open(&host).await;
    stream.find(|_, _| Some(())).await;

    add_project(&host, clone.path(), "https://github.com/acme/widgets").await;

    stream
        .find(|_, data| data.contains(r#""name":"Widgets""#).then_some(()))
        .await;
}

const ISSUES_QUERY: &str = include_str!("../src/github_issues.graphql");
/// Recorded from this repository with a page size of 20, so the replay spans three pages. The states
/// that the tests lean on are set here, since a new recording has those of its own day.
static RECORDED_ISSUES: LazyLock<String> = LazyLock::new(|| {
    let recorded = include_str!("../fakes/fixtures/github-issues-paged.json");
    let issue = |state: &str, label: &str, assignees: &[&str]| {
        let mut issue = facts(&[label], assignees);
        issue["state"] = state.into();
        issue["stateReason"] = Value::Null;
        issue["closedByPullRequestsReferences"] = json!({"nodes": []});
        issue
    };
    let changes: Vec<(u64, Value)> = (1..=45)
        .map(|number| match number {
            2 => (number, issue("CLOSED", "research", &["kurokeita"])),
            1..38 => (number, issue("CLOSED", "research", &[])),
            45 => (number, issue("OPEN", "ready-for-human", &[])),
            _ => (number, issue("OPEN", "ready-for-agent", &[])),
        })
        .collect();
    with_changes(recorded, &changes)
});

fn poll_scenario(issues: &str, exit: i32) -> Value {
    let repo = "kurokeita/agents_farm";
    let query = format!("query={ISSUES_QUERY}");
    json!({"gh": [
        {"args": ["api", "graphql", "--paginate", "--slurp", "-f", "owner=kurokeita",
                  "-f", "name=agents_farm", "-f", "operationName=Issues", "-f", query],
         "stdout": if exit == 0 { issues } else { "" },
         "stderr": if exit == 0 { "" } else { "gh: HTTP 401: Bad credentials" }, "exit": exit},
        {"args": ["issue", "list", "--repo", repo, "--state", "all", "--limit", "1", "--json", "number"],
         "stdout": "[]"},
        {"args": ["repo", "view", repo, "--json", "nameWithOwner"], "stdout": "{}"},
    ]})
}

async fn poll_until(host: &Host, done: impl Fn(&Value) -> bool) -> Value {
    let first_poll = |snapshot: &Value| {
        let polls = snapshot["farm"]["polls"].as_object()?;
        polls.values().next().cloned()
    };
    let snapshot = snapshot_until(host, |s| first_poll(s).is_some_and(|p| done(&p))).await;
    first_poll(&snapshot).unwrap()
}

async fn snapshot_until(host: &Host, done: impl Fn(&Value) -> bool) -> Value {
    EventStream::open(host).await.snapshot_until(done).await
}

fn item(poll: &Value, number: u64) -> Option<&Value> {
    poll["workItems"]
        .as_array()?
        .iter()
        .find(|w| w["number"] == number)
}

async fn add_this_repo(host: &Host) -> tempfile::TempDir {
    let clone = clone_with_origin(Some("https://github.com/kurokeita/agents_farm.git"));
    let url = "https://github.com/kurokeita/agents_farm";
    let (status, body) = add_project(host, clone.path(), url).await;
    assert_eq!(status, 200, "{body}");
    clone
}

#[tokio::test]
async fn a_poll_derives_work_items_and_follows_changes_between_polls() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 0));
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

    let changed = issues_with(&[
        (38, json!({"assignees": {"nodes": [{"login": "someone"}]}})),
        (39, json!({"state": "CLOSED", "stateReason": "NOT_PLANNED"})),
    ]);
    host.script(&poll_scenario(&changed, 0));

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
    let host = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 0));
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;

    host.script(&poll_scenario(&RECORDED_ISSUES, 1));
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(
        poll["workItems"].as_array().unwrap().len(),
        44,
        "items stay while stale"
    );

    host.script(&poll_scenario(&RECORDED_ISSUES, 0));
    poll_until(&host, |p| p["status"] == "ok").await;
}

#[tokio::test]
async fn a_failing_poll_keeps_one_notice_until_the_next_good_poll() {
    let failing = |stderr: &str| {
        let mut scenario = poll_scenario(&RECORDED_ISSUES, 1);
        scenario["gh"][0]["stderr"] = stderr.into();
        scenario
    };
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), failing("gh: Bad credentials (HTTP 401)\n"));
    let _clone = add_this_repo(&host).await;
    let notice = async |reason: &str| {
        let snapshot = snapshot_until(&host, |s| s["inbox"][0]["reason"] == reason).await;
        assert_eq!(snapshot["inbox"].as_array().unwrap().len(), 1);
        snapshot["inbox"][0].clone()
    };

    let logged_out = notice("auth failed").await;
    assert_eq!(
        logged_out,
        json!({
            "id": logged_out["id"], "createdAt": logged_out["createdAt"],
            "kind": "notice", "project": 1, "workItem": null,
            "run": null, "stage": null, "agent": null,
            "title": "Tracker login failed", "body": logged_out["body"],
            "reason": "auth failed", "actions": [],
        })
    );
    assert!(
        logged_out["body"]
            .as_str()
            .unwrap()
            .contains("gh auth login")
    );

    host.script(&failing("dial tcp: connection refused\n"));
    let broken = notice("poll failed").await;
    assert_eq!(broken["title"], "Tracker poll failed");
    assert_eq!(broken["body"], "dial tcp: connection refused");
    assert_eq!(broken["id"], logged_out["id"], "it is the same entry");

    host.script(&failing(
        "To get started with GitHub CLI, please run:  gh auth login\n",
    ));
    notice("auth failed").await;

    drop(host);
    let restarted = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 0));
    snapshot_until(&restarted, |s| s["inbox"] == json!([])).await;
}

const TRACKER_TIMEOUT: (&str, u64) = ("AGENTS_FARM_TRACKER_TIMEOUT_MS", 3000);
const TIMED_OUT: &str = "gh gave no answer within 3s, so the factory ended it";

#[tokio::test]
async fn a_poll_that_never_answers_is_ended_and_the_next_one_works() {
    let data = tempfile::tempdir().unwrap();
    let scenario = poll_scenario(&RECORDED_ISSUES, 0);
    let host = Host::start_with_env(data.path(), scenario, &[TRACKER_TIMEOUT]);
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;
    let [gh, working, hanging, hung] =
        ["gh", "working", "hanging", "hung"].map(|f| host.fakes.path().join(f));
    // A shell around the program that does the work, as Homebrew's `az` is.
    let script = "#!/bin/sh\nsleep 60 &\necho $! >> \"${0%/*}/hung\"\nwait\n";
    std::fs::write(&hanging, script).unwrap();
    let runnable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&hanging, runnable).unwrap();
    std::fs::rename(&gh, &working).unwrap();
    std::fs::rename(&hanging, &gh).unwrap();

    let said = |s: &Value| s["inbox"][0]["body"] == TIMED_OUT;
    let snapshot = snapshot_until(&host, said).await;

    assert_eq!(snapshot["inbox"][0]["reason"], "poll failed");
    assert_eq!(snapshot["farm"]["polls"]["1"]["status"], "failed");
    let hung = std::fs::read_to_string(hung).unwrap();
    let first: Value = hung.lines().next().unwrap().parse().unwrap();
    assert!(!is_alive(&first), "its child goes with it");

    std::fs::rename(&working, &gh).unwrap();
    snapshot_until(&host, |s| {
        s["inbox"] == json!([]) && s["farm"]["polls"]["1"]["status"] == "ok"
    })
    .await;
}

#[tokio::test]
async fn a_failed_first_poll_is_failed_not_waiting() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 1));
    let _clone = add_this_repo(&host).await;

    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["workItems"], Value::Null);
}

#[tokio::test]
async fn a_new_tracker_url_drops_the_old_work_items() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 0));
    let clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;

    let url = "https://github.com/acme/widgets";
    let (status, body) = edit_project(&host, 1, clone.path(), url).await;
    assert_eq!(status, 200, "{body}");

    // acme/widgets has no scripted poll, so its polls fail and nothing refills the items.
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["workItems"], Value::Null);
}

#[tokio::test]
async fn a_new_tracker_url_is_polled_at_once() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_polling(data.path(), poll_scenario(&RECORDED_ISSUES, 0), 60_000);
    let clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;

    let url = "https://github.com/acme/widgets";
    let (status, body) = edit_project(&host, 1, clone.path(), url).await;
    assert_eq!(status, 200, "{body}");

    // acme/widgets has no scripted poll, so a failed status shows that it was read.
    poll_until(&host, |p| p["status"] == "failed").await;
}

#[tokio::test]
async fn a_late_save_that_brings_the_old_tracker_url_back_brings_its_work_items_back_too() {
    let (data, gates) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let [gate, asked] = ["gate", "gate.asked"].map(|name| gates.path().join(name));
    let scenario = with_widgets_too(poll_scenario(&RECORDED_ISSUES, 0));
    let host = Host::start_with(data.path(), scenario.clone());
    let clone = add_this_repo(&host).await;
    let [ours, theirs] = ["kurokeita/agents_farm", "acme/widgets"];
    let shows = async |repo: &str| {
        let url = format!("https://github.com/{repo}/issues/{TRIAGED}");
        let is_shown = |p: &Value| item(p, TRIAGED).is_some_and(|w| w["url"] == url);
        poll_until(&host, |p| p["status"] == "ok" && is_shown(p)).await
    };
    shows(ours).await;
    let mut held = scenario;
    let auth_check = held["gh"].as_array_mut().unwrap().iter_mut();
    let auth_check =
        auth_check.filter(|call| call["args"][0] == "issue" && call["args"][3] == ours);
    auth_check.for_each(|call| call["until"] = json!(gate));
    host.script(&held);

    let another_save = async {
        wait_for(|| asked.exists()).await;
        let url = format!("https://github.com/{theirs}");
        let (status, body) = edit_project(&host, 1, clone.path(), &url).await;
        assert_eq!(status, 200, "{body}");
        shows(theirs).await;
        std::fs::write(&gate, "").unwrap();
    };
    let url = format!("https://github.com/{ours}");
    let late_save = edit_project(&host, 1, clone.path(), &url);
    let ((status, body), ()) = tokio::join!(late_save, another_save);

    assert_eq!(status, 200, "{body}");
    assert_eq!(projects(&host).await[0]["trackerUrl"], url);
    shows(ours).await;
}

#[tokio::test]
async fn after_a_restart_the_first_poll_fills_the_work_items() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 0));
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["workItems"].is_array()).await;
    drop(host);

    let restarted = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 0));
    let poll = poll_until(&restarted, |p| p["workItems"].is_array()).await;
    assert_eq!(poll["status"], "ok");
}

/// The recorded issues with some fields of some issues replaced.
fn issues_with(changes: &[(u64, Value)]) -> String {
    with_changes(&RECORDED_ISSUES, changes)
}

fn with_changes(issues: &str, changes: &[(u64, Value)]) -> String {
    let mut pages: Value = serde_json::from_str(issues).unwrap();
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

fn drafted(assignees: &[&str]) -> Value {
    let logins: Vec<_> = assignees.iter().map(|l| json!({"login": l})).collect();
    json!({
        "assignees": {"nodes": logins},
        "closedByPullRequestsReferences": {"nodes": [
            {"isDraft": true, "state": "OPEN", "url": PULL_REQUEST, "headRefOid": ""}]},
    })
}

#[tokio::test]
async fn work_items_in_progress_get_plots_that_keep_their_place_across_a_restart() {
    let data = tempfile::tempdir().unwrap();
    let mut changes = vec![
        (41, facts(&[], &["kurokeita"])),
        (38, drafted(&[])),
        (39, drafted(&["kurokeita"])),
        (40, drafted(&["someone"])),
        (42, facts(&[], &["someone"])),
    ];
    let host = Host::start_with(data.path(), poll_scenario(&issues_with(&changes), 0));
    let _clone = add_this_repo(&host).await;
    let poll = poll_until(&host, |p| p["status"] == "ok").await;
    assert_eq!(poll["plots"], json!([39, 41]));

    changes.push((39, json!({"state": "CLOSED"})));
    host.script(&poll_scenario(&issues_with(&changes), 0));
    poll_until(&host, |p| p["plots"] == json!([null, 41])).await;
    drop(host);

    let restarted = Host::start_with(data.path(), poll_scenario(&RECORDED_ISSUES, 1));
    let poll = poll_until(&restarted, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], json!([null, 41]));
    assert_eq!(poll["workItems"], Value::Null);
}

#[tokio::test]
async fn another_spelling_of_the_same_tracker_url_keeps_the_plots() {
    let data = tempfile::tempdir().unwrap();
    let issues = issues_with(&[(41, facts(&[], &["kurokeita"]))]);
    let host = Host::start_with(data.path(), poll_scenario(&issues, 0));
    let clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["plots"] == json!([41])).await;

    host.script(&poll_scenario(&issues, 1));
    let url = "https://github.com/Kurokeita/Agents_Farm.git/";
    let (status, body) = edit_project(&host, 1, clone.path(), url).await;
    assert_eq!(status, 200, "{body}");
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], json!([41]));
}

#[tokio::test]
async fn a_new_tracker_url_clears_the_plots_for_good() {
    let data = tempfile::tempdir().unwrap();
    let issues = issues_with(&[(41, facts(&[], &["kurokeita"]))]);
    let host = Host::start_with(data.path(), poll_scenario(&issues, 0));
    let clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["plots"] == json!([41])).await;

    let url = "https://github.com/acme/widgets";
    let (status, body) = edit_project(&host, 1, clone.path(), url).await;
    assert_eq!(status, 200, "{body}");
    let poll = poll_until(&host, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], json!([null]));
    drop(host);

    let restarted = Host::start_with(data.path(), poll_scenario(&issues, 1));
    let poll = poll_until(&restarted, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], json!([null]));
}

#[tokio::test]
async fn a_new_tracker_url_leaves_the_runs_of_the_old_one_behind() {
    let claude = json!({"result": done()});
    let mut scenario = triage_scenario(facts(&[], &[]), &[CLAIM], claude);
    let other_repo = json!({
        "args": ["api", "graphql", "--paginate", "--slurp", "-f", "owner=acme",
                 "-f", "name=widgets", "-f", "operationName=Issues",
                 "-f", format!("query={ISSUES_QUERY}")],
        "stdout": issues_with(&[(TRIAGED, facts(&[], &[]))]),
    });
    scenario["gh"].as_array_mut().unwrap().push(other_repo);
    let farm = TriageFarm::start(&scenario).await;
    assert_eq!(farm.plant().await.0, 200);
    farm.until_paused().await;

    let origin = "https://github.com/acme/widgets.git";
    git(farm.clone.path(), &["remote", "set-url", "origin", origin]);
    let url = "https://github.com/acme/widgets";
    let (status, body) = edit_project(&farm.host, 1, farm.clone.path(), url).await;
    assert_eq!(status, 200, "{body}");

    let poll = poll_until(&farm.host, |p| p["status"] == "ok").await;
    let same_number = item(&poll, TRIAGED).unwrap();
    assert_eq!(same_number["agentActive"], false);
    assert_ne!(same_number["state"], "triaging");
    assert_eq!(poll["runs"], json!({}));
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
}

#[tokio::test]
async fn runs_of_two_trackers_on_the_same_number_keep_their_own_worktrees() {
    let seed = facts(&["needs-info"], &["kurokeita"]);
    let scenario = with_widgets_too(triage_scenario(seed, &[], json!({"until": "/never"})));
    let farm = TriageFarm::start(&scenario).await;
    assert_eq!(farm.plant().await.0, 200);
    wait_for(|| !farm.host.calls("stdin").is_empty()).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    let clone = farm.clone.path();
    let local = farm.remote.path().to_str().unwrap();
    let url = "https://github.com/acme/widgets";
    git(clone, &["remote", "set-url", "origin", url]);
    let (status, body) = edit_project(&farm.host, 1, clone, url).await;
    assert_eq!(status, 200, "{body}");
    git(clone, &["remote", "set-url", "origin", local]);
    poll_until(&farm.host, |p| p["status"] == "ok").await;
    let (status, body) = farm.plant().await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(farm.worktrees(), 2);

    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    assert_eq!(farm.worktrees(), 1, "the live run keeps its own");
}

const TRIAGED: u64 = 41;
const CLAIM: &str = "--add-assignee @me";
const RELEASE: &str = "--remove-assignee @me";
const CLAUDE_RECORDING: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/fakes/fixtures/claude-triage.jsonl"
);

fn facts(labels: &[&str], assignees: &[&str]) -> Value {
    let named = |key: &str, values: &[&str]| -> Vec<_> {
        values.iter().map(|v| json!({ key: v })).collect()
    };
    json!({
        "labels": {"nodes": named("name", labels)},
        "assignees": {"nodes": named("login", assignees)},
    })
}

/// The tracker with work item 41 as `facts` says, and a `claude` that replays the recording and
/// asks nothing, unless `claude` says otherwise. A `gh issue edit` whose change is not in `writes` fails.
fn triage_scenario(facts: Value, writes: &[&str], claude: Value) -> Value {
    let issues = issues_with(&[(TRIAGED, facts)]);
    let pages: Value = serde_json::from_str(&issues).unwrap();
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
    let one = json!({"data": {
        "viewer": {"login": "kurokeita"}, "repository": {"issue": issue}}});
    let mut scenario = poll_scenario(&issues, 0);
    let gh = scenario["gh"].as_array_mut().unwrap();
    gh.push(json!({
        "args": ["api", "graphql", "-F", format!("number={TRIAGED}"), "-f", "owner=kurokeita",
                 "-f", "name=agents_farm", "-f", "operationName=OneIssue",
                 "-f", format!("query={ISSUES_QUERY}")],
        "stdout": one.to_string(),
    }));
    gh.push(review_threads(PULL_REQUEST, &[&[]]));
    for write in writes {
        let number = TRIAGED.to_string();
        let mut args = vec!["issue", "edit", &number, "--repo", "kurokeita/agents_farm"];
        args.extend(write.split(' '));
        gh.push(json!({ "args": args }));
    }
    scenario["claude"] = json!({"replay": CLAUDE_RECORDING, "asks": false});
    scenario["claude"]
        .as_object_mut()
        .unwrap()
        .extend(claude.as_object().unwrap().clone());
    scenario
}

/// The review threads of pull request 7, which answers to `url`, in pages.
fn review_threads(url: &str, pages: &[&[Value]]) -> Value {
    let pages: Vec<_> = pages
        .iter()
        .map(|threads| {
            let threads = json!({"pageInfo": {}, "nodes": threads});
            let pull_request = json!({"url": url, "reviewThreads": threads});
            json!({"data": {
                "viewer": {"login": "kurokeita"}, "repository": {"pullRequest": pull_request}}})
        })
        .collect();
    json!({
        "args": ["api", "graphql", "--paginate", "--slurp", "-F", "number=7", "-f",
                 "owner=kurokeita", "-f", "name=agents_farm", "-f", "operationName=ReviewThreads",
                 "-f", format!("query={ISSUES_QUERY}")],
        "stdout": json!(pages).to_string(),
    })
}

fn gh_calls_for_repo(scenario: &Value, owner: &str, name: &str) -> Value {
    let ours = scenario["gh"].to_string();
    let theirs = ours
        .replace("owner=kurokeita", &format!("owner={owner}"))
        .replace("name=agents_farm", &format!("name={name}"))
        .replace("kurokeita/agents_farm", &format!("{owner}/{name}"));
    serde_json::from_str(&theirs).unwrap()
}

fn with_widgets_too(mut scenario: Value) -> Value {
    let theirs = gh_calls_for_repo(&scenario, "acme", "widgets");
    let theirs = theirs.as_array().unwrap().clone();
    scenario["gh"].as_array_mut().unwrap().extend(theirs);
    scenario
}

fn done() -> Value {
    json!({"structured_output": {"status": "done", "summary": "Tagged and briefed."}})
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

/// On a machine with six more runs of the suite a wait took up to 25 seconds. The limit stays under
/// the 60 seconds that a stuck fake lives, so a wait for its end still shows that the host ended it.
async fn wait_for(done: impl Fn() -> bool) {
    let waiting = async {
        while !done() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), waiting)
        .await
        .expect("waited too long");
}

async fn read_to_stage_end(stream: &mut EventStream) -> Vec<Value> {
    let mut events: Vec<Value> = vec![];
    stream
        .find(|name, data| {
            if name == "agent" {
                events.push(serde_json::from_str(data).unwrap());
            }
            (events.last()?["event"]["type"] == "stage-end").then_some(())
        })
        .await;
    events
}

async fn busy_farmhands(host: &Host) -> Value {
    snapshot_until(host, |_| true).await["farm"]["farmhands"]["busy"].clone()
}

struct TriageFarm {
    host: Host,
    data: tempfile::TempDir,
    clone: tempfile::TempDir,
    remote: tempfile::TempDir,
}

impl TriageFarm {
    async fn start(scenario: &Value) -> TriageFarm {
        TriageFarm::start_polling(scenario, 100).await
    }

    async fn start_polling(scenario: &Value, poll_interval_ms: u64) -> TriageFarm {
        let data = tempfile::tempdir().unwrap();
        let host = Host::start_polling(data.path(), scenario.clone(), poll_interval_ms);
        let clone = add_this_repo(&host).await;
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
        let script = clone.path().join(SETUP_SCRIPT);
        std::fs::create_dir(script.parent().unwrap()).unwrap();
        std::fs::write(&script, "#!/bin/sh\neval \"$1\"\n").unwrap();
        let runnable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&script, runnable).unwrap();
        git(clone.path(), &["add", "."]);
        git(clone.path(), &["commit", "-q", "-m", "first"]);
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

    /// The dev holds the work item already, so its triage writes nothing to the tracker.
    async fn claimed(claude: Value) -> TriageFarm {
        let seed = facts(&["needs-info"], &["kurokeita"]);
        TriageFarm::start(&triage_scenario(seed, &[], claude)).await
    }

    async fn plant(&self) -> (u16, Value) {
        self.start_run("triage", &run_settings()).await
    }

    async fn plant_item(&self, number: u64) -> (u16, Value) {
        let path = format!("/api/projects/1/work-items/{number}/triage");
        send(reqwest::Method::POST, &self.host, &path, &run_settings()).await
    }

    async fn start_run(&self, command: &str, settings: &Value) -> (u16, Value) {
        let path = format!("/api/projects/1/work-items/{TRIAGED}/{command}");
        send(reqwest::Method::POST, &self.host, &path, settings).await
    }

    /// Pause, Stop or Retry stage of the first run.
    async fn command(&self, command: &str, body: &Value) -> (u16, Value) {
        self.command_of(1, command, body).await
    }

    async fn command_of(&self, run: u64, command: &str, body: &Value) -> (u16, Value) {
        let path = format!("/api/runs/{run}/{command}");
        send(reqwest::Method::POST, &self.host, &path, body).await
    }

    async fn until_run_is(&self, state: &str) {
        poll_until(&self.host, |poll| {
            poll["runs"][TRIAGED.to_string()][0]["state"] == state
        })
        .await;
    }

    /// What each agent read first.
    fn prompts(&self) -> Vec<String> {
        let stdin = self.host.calls("stdin");
        let contents = stdin.iter().map(|c| &c["stdin"]["message"]["content"]);
        contents
            .filter_map(|c| c.as_str().map(String::from))
            .collect()
    }

    async fn until(&self, state: &str, active: bool) -> Value {
        poll_until(&self.host, |poll| {
            item(poll, TRIAGED).is_some_and(|w| {
                w["state"] == state && w["agentActive"] == active && w["pending"] == false
            })
        })
        .await
    }

    /// A paused run holds no farmhand.
    async fn until_paused(&self) {
        self.until_run_is("paused").await;
        assert_eq!(busy_farmhands(&self.host).await, json!([]));
        self.until("triaging", true).await;
    }

    fn farmhand(waiting_on_dev: bool) -> Value {
        json!([{"farmhand": 0, "project": 1, "workItem": TRIAGED,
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

    fn recording_with_skills(&self, skills: &[&str]) -> std::path::PathBuf {
        let recorded = std::fs::read_to_string(CLAUDE_RECORDING).unwrap();
        let (init, rest) = recorded.split_once('\n').unwrap();
        let mut init: Value = serde_json::from_str(init).unwrap();
        init["skills"] = json!(skills);
        let file = self.host.fakes.path().join(format!("with {skills:?}"));
        std::fs::write(&file, format!("{init}\n{rest}")).unwrap();
        file
    }

    /// A farm whose planted agent writes `lines` and then ends done.
    async fn asked(lines: &[Value]) -> TriageFarm {
        let farm = TriageFarm::claimed(json!({})).await;
        farm.script_agent(lines);
        assert_eq!(farm.plant().await.0, 200);
        farm
    }

    /// The next agent writes `lines` and then ends done.
    fn script_agent(&self, lines: &[Value]) {
        let replay = self.host.fakes.path().join("replay");
        let result = json!({"type": "result", "subtype": "success"});
        let lines: Vec<_> = lines
            .iter()
            .chain([&result])
            .map(|l| l.to_string())
            .collect();
        std::fs::write(&replay, lines.join("\n")).unwrap();
        let claude = json!({"replay": replay, "asks": true, "result": done()});
        let seed = facts(&["needs-info"], &["kurokeita"]);
        self.host.script(&triage_scenario(seed, &[], claude));
    }

    async fn inbox_of(&self, count: usize) -> Vec<Value> {
        let has_count = |s: &Value| s["inbox"].as_array().unwrap().len() == count;
        let snapshot = snapshot_until(&self.host, has_count).await;
        snapshot["inbox"].as_array().unwrap().clone()
    }

    async fn answer(&self, entry: &Value, answers: &[&str]) -> u16 {
        answer(&self.host, entry, answers).await
    }

    fn control_responses(&self) -> Vec<Value> {
        let stdin = self.host.calls("stdin");
        stdin[1..].iter().map(|c| c["stdin"].clone()).collect()
    }

    async fn feedback(&self, text: &str, now: bool) -> (u16, Value) {
        let body = json!({"text": text, "now": now});
        self.command("feedback", &body).await
    }

    /// Until the pane shows exactly this feedback as not read yet.
    async fn until_unread(&self, texts: &[&str]) {
        poll_until(&self.host, |poll| {
            poll["runs"][TRIAGED.to_string()][0]["feedback"] == json!(texts)
        })
        .await;
    }

    async fn dev_messages(&self) -> Vec<Value> {
        let loaded = transcript(&self.host).await.1;
        let events = loaded["events"].as_array().unwrap().iter();
        events
            .map(|e| &e["event"])
            .filter(|e| e["role"] == "dev")
            .map(|e| e["text"].clone())
            .collect()
    }
}

async fn answer(host: &Host, entry: &Value, answers: &[&str]) -> u16 {
    let path = format!("/api/inbox/{}/answer", entry["id"]);
    let body = json!({ "answers": answers });
    send(reqwest::Method::POST, host, &path, &body).await.0
}

/// The argument after `option` in a recorded `claude` call.
fn option_value<'a>(call: &'a Value, option: &str) -> Option<&'a str> {
    let args = call["claude"].as_array().unwrap();
    let place = args.iter().position(|arg| arg == option)?;
    args[place + 1].as_str()
}

fn request(id: &str, tool: &str, input: &Value) -> Value {
    json!({"type": "control_request", "request_id": id,
        "request": {"subtype": "can_use_tool", "tool_name": tool, "input": input}})
}

fn question(text: &str, multi_select: bool) -> Value {
    let option = |label| json!({"label": label, "description": ""});
    json!({"question": text, "header": "Pick", "multiSelect": multi_select,
        "options": [option("One"), option("Two")]})
}

fn allowed(request: &str, input: &Value, answers: Value) -> Value {
    let mut updated = input.clone();
    updated["answers"] = answers;
    json!({"type": "control_response", "response": {
        "subtype": "success", "request_id": request,
        "response": {"behavior": "allow", "updatedInput": updated}}})
}

#[tokio::test]
async fn a_question_waits_in_the_inbox_until_the_dev_answers_it() {
    let claude = json!({"asks": true, "result": done()});
    let farm = TriageFarm::claimed(claude).await;
    farm.plant().await;

    let entries = farm.inbox_of(1).await;

    let entry = &entries[0];
    let recording = std::fs::read_to_string(CLAUDE_RECORDING).unwrap();
    let mut lines = recording.lines().map(|l| serde_json::from_str(l).unwrap());
    let asked: Value = lines
        .find(|l: &Value| l["type"] == "control_request")
        .unwrap();
    let question = &asked["request"]["input"]["questions"][0];
    assert!(entry["createdAt"].as_u64().unwrap() > 1_700_000_000_000);
    assert_eq!(
        *entry,
        json!({
            "id": entry["id"], "createdAt": entry["createdAt"],
            "kind": "question", "project": 1, "workItem": TRIAGED,
            "run": 1, "stage": "triage", "agent": 1,
            "title": "Question from triage · Farewell", "body": question["question"],
            "options": question["options"], "multiSelect": question["multiSelect"],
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
    assert_eq!(
        farm.control_responses(),
        [allowed(
            asked["request_id"].as_str().unwrap(),
            &asked["request"]["input"],
            json!({(question["question"].as_str().unwrap()): "Bye"})
        )]
    );
    assert_eq!(farm.answer(entry, &["Bye"]).await, 404, "it closed");
}

#[tokio::test]
async fn every_question_of_a_request_is_an_entry_and_one_response_answers_them_all() {
    let input = json!({"questions": [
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
    let answers = json!({
        "Which?": "Two", "Which ones?": "One, Two", "Why?": "Because I say so"});
    assert_eq!(farm.control_responses(), [allowed("ask", &input, answers)]);
}

#[tokio::test]
async fn any_other_tool_and_an_unreadable_question_are_denied_and_the_run_goes_on() {
    let command = json!({"command": "rm -r build"});
    let farm = TriageFarm::asked(&[
        request("a", "Bash", &command),
        request("b", "AskUserQuestion", &json!({"questions": []})),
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
    let input = json!({"questions": [question("Which?", false)]});
    let failed = json!({"type": "result", "subtype": "error_during_execution"});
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
async fn a_result_with_half_an_emoji_ends_the_stage() {
    let farm = TriageFarm::claimed(json!({})).await;
    let replay = farm.host.fakes.path().join("replay");
    let result = r#"{"type":"result","subtype":"success",
        "structured_output":{"status":"done","summary":"Cut \ud83c"}}"#;
    std::fs::write(&replay, result.replace('\n', "")).unwrap();
    let seed = facts(&["needs-info"], &["kurokeita"]);
    let scenario = triage_scenario(seed, &[], json!({ "replay": replay }));
    farm.host.script(&scenario);

    farm.plant().await;

    farm.until_run_is("finished").await;
    let log = std::fs::read_to_string(farm.run_file("agent-1.jsonl")).unwrap();
    assert!(log.contains(r"Cut \ud83c"), "it is logged as it came");
    let events = transcript(&farm.host).await.1["events"].clone();
    let end = &events.as_array().unwrap().last().unwrap()["event"];
    assert_eq!(end["outcome"]["summary"], "Cut \u{fffd}");
}

#[tokio::test]
async fn a_question_closes_when_its_agent_dies() {
    let input = json!({"questions": [question("Which?", false)]});
    let farm = TriageFarm::asked(&[request("ask", "AskUserQuestion", &input)]).await;
    let entries = farm.inbox_of(1).await;
    let pid = farm.host.calls("claude")[0]["pid"].to_string();

    assert!(Command::new("kill").arg(pid).status().unwrap().success());

    farm.until_run_is("paused").await;
    assert_eq!(farm.inbox_of(1).await[0]["reason"], "failed");
    assert_eq!(farm.answer(&entries[0], &["One"]).await, 404);
}

#[tokio::test]
async fn a_run_paused_with_a_question_open_resumes_that_agent_s_session() {
    let input = json!({"questions": [question("Which?", false)]});
    let farm = TriageFarm::asked(&[request("ask", "AskUserQuestion", &input)]).await;
    farm.inbox_of(1).await;

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    farm.inbox_of(0).await;
    farm.until_run_is("paused").await;
    farm.until_paused().await;
    assert!(farm.control_responses().is_empty(), "the interrupt cancels");
    let interrupts = farm.host.calls("interrupt");
    let request = &interrupts[0]["interrupt"];
    assert_eq!(request["type"], "control_request");
    assert_eq!(
        request["request"],
        json!({"subtype": "interrupt", "cancel_queued": true})
    );
    assert_eq!(farm.command("pause", &json!({})).await.0, 409);

    let note = json!({"note": "Prefer One."});
    assert_eq!(farm.command("retry", &note).await.0, 200);

    let entries = farm.inbox_of(1).await;
    assert_eq!(
        (&entries[0]["kind"], &entries[0]["agent"]),
        (&"question".into(), &2.into())
    );
    let calls = farm.host.calls("claude");
    assert_eq!(
        option_value(&calls[1], "--resume"),
        option_value(&calls[0], "--session-id")
    );
    assert_eq!(option_value(&calls[1], "--session-id"), None);
    assert_eq!(option_value(&calls[1], "--permission-mode"), Some("auto"));
    let prompt = &farm.prompts()[1];
    assert!(prompt.starts_with("Continue."), "{prompt}");
    let end = "Prefer One.\n\nTracker writes are switched on.";
    assert!(prompt.ends_with(end), "{prompt}");
    assert_eq!(farm.answer(&entries[0], &["One"]).await, 200);
    farm.until("needs-info", false).await;
}

#[tokio::test]
async fn an_answer_that_comes_after_the_pause_keeps_the_session() {
    let farm = TriageFarm::claimed(json!({})).await;
    let input = json!({"questions": [question("Which?", false)]});
    let replay = farm.host.fakes.path().join("replay");
    let ask = request("ask", "AskUserQuestion", &input);
    std::fs::write(&replay, format!("{ask}\n{{\"type\":\"result\"}}")).unwrap();
    let seed = facts(&["needs-info"], &["kurokeita"]);
    let claude = json!({"replay": replay, "asks": true, "stuck": true});
    farm.host.script(&triage_scenario(seed, &[], claude));
    farm.plant().await;
    let entries = farm.inbox_of(1).await;

    let answer = async {
        wait_for(|| !farm.host.calls("interrupt").is_empty()).await;
        farm.answer(&entries[0], &["One"]).await
    };
    let nothing = json!({});
    let (paused, answered) = tokio::join!(farm.command("pause", &nothing), answer);

    assert_eq!((paused.0, answered), (200, 409));
    farm.inbox_of(0).await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    wait_for(|| farm.host.calls("claude").len() == 2).await;
    let calls = farm.host.calls("claude");
    assert_eq!(
        option_value(&calls[1], "--resume"),
        option_value(&calls[0], "--session-id")
    );
}

#[tokio::test]
async fn the_dev_s_own_pause_raises_no_notice_and_the_session_resumes_every_time() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    farm.plant().await;
    farm.until_agent_spoke(1).await;

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    farm.until_paused().await;
    farm.inbox_of(0).await;
    assert_eq!(farm.worktrees(), 1);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    wait_for(|| farm.host.calls("stdin").len() == 2).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    let seed = facts(&["needs-info"], &["kurokeita"]);
    farm.host
        .script(&triage_scenario(seed, &[], json!({"result": done()})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    let calls = farm.host.calls("claude");
    let session = option_value(&calls[0], "--session-id");
    assert_eq!(option_value(&calls[1], "--resume"), session);
    assert_eq!(option_value(&calls[2], "--resume"), session);
    assert!(farm.prompts()[2].starts_with("Continue."));

    let load = async |agent: i64| -> Value {
        let url = format!("{}/api/agents/{agent}/transcript", farm.host.base);
        reqwest::get(url).await.unwrap().json().await.unwrap()
    };
    let events = |of: &Value, key: &str| of[key].as_array().unwrap().clone();
    let (first, second, third) = (load(1).await, load(2).await, load(3).await);
    assert_eq!(first["earlier"], json!([]));
    let end = &events(&first, "events").pop().unwrap()["event"];
    assert_eq!(end["outcome"]["status"], "interrupted");
    let both = [events(&first, "events"), events(&second, "events")].concat();
    assert_eq!(events(&third, "earlier"), both, "the oldest first");

    std::fs::write(farm.run_file("agent-1.outcome.json"), "").unwrap();
    let rest = load(3).await;
    assert_eq!(rest["earlier"], second["events"], "a damaged one is out");
    assert_eq!(rest["events"], third["events"]);
    std::fs::remove_file(farm.run_file("agent-1.jsonl")).unwrap();
    let rest = load(3).await;
    assert_eq!(rest["earlier"], second["events"], "a deleted one too");
}

/// The scenario of `TriageFarm::claimed` with these work items too. Each reads like the triaged one.
fn claimed_with_items(claude: Value, numbers: std::ops::Range<u64>) -> Value {
    let seed = facts(&["needs-info"], &["kurokeita"]);
    let mut scenario = triage_scenario(seed, &[], claude);
    let gh = scenario["gh"].as_array_mut().unwrap();
    let field = |number: u64| json!(format!("number={number}"));
    let is_the_read = |call: &&Value| call["args"].as_array().unwrap().contains(&field(TRIAGED));
    let read = gh.iter().find(is_the_read).unwrap().clone();
    for number in numbers {
        let mut read = read.clone();
        let args = read["args"].as_array_mut().unwrap();
        *args.iter_mut().find(|a| **a == field(TRIAGED)).unwrap() = field(number);
        let issue = read["stdout"].as_str().unwrap();
        let (from, to) = (
            format!("\"number\":{TRIAGED}"),
            format!("\"number\":{number}"),
        );
        read["stdout"] = issue.replace(&from, &to).into();
        gh.push(read);
    }
    scenario
}

/// Each busy farmhand by its work item.
async fn farmhands_by_item(host: &Host) -> BTreeMap<u64, u64> {
    let busy = busy_farmhands(host).await;
    let busy = busy.as_array().unwrap().iter();
    busy.map(|b| {
        (
            b["workItem"].as_u64().unwrap(),
            b["farmhand"].as_u64().unwrap(),
        )
    })
    .collect()
}

#[tokio::test]
async fn a_pause_frees_the_farmhand_for_another_run_and_resume_takes_a_free_one() {
    let scenario = claimed_with_items(json!({"until": "/never"}), 100..101);
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;
    farm.until_agent_spoke(1).await;

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_paused().await;
    assert_eq!(farm.plant_item(100).await.0, 200);

    assert_eq!(farmhands_by_item(&farm.host).await, [(100, 0)].into());
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    let both = [(100, 0), (TRIAGED, 1)].into();
    assert_eq!(farmhands_by_item(&farm.host).await, both);
    let busy = busy_farmhands(&farm.host).await;
    let mut busy = busy.as_array().unwrap().iter();
    let resumed = busy.find(|b| b["workItem"] == TRIAGED).unwrap();
    assert_eq!(resumed["planted"], false, "it fetches no seed");

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    assert_eq!(farm.command_of(2, "stop", &json!({})).await.0, 200);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    let last_freed = [(TRIAGED, 0)].into();
    assert_eq!(farmhands_by_item(&farm.host).await, last_freed);
}

#[tokio::test]
async fn resume_and_retry_stage_wait_while_every_farmhand_is_busy() {
    let live = json!({"until": "/never"});
    for (claude, failed) in [(live.clone(), false), (json!({"result": null}), true)] {
        let farm = TriageFarm::start(&claimed_with_items(claude, 100..113)).await;
        farm.plant().await;
        if !failed {
            farm.until_agent_spoke(1).await;
            assert_eq!(farm.command("pause", &json!({})).await.0, 200);
        }
        farm.until_paused().await;
        let notices = farm.inbox_of(failed.into()).await;
        assert_eq!(farm.feedback("Prefer S3.", false).await.0, 200);
        farm.host
            .script(&claimed_with_items(live.clone(), 100..113));
        for number in 100..112 {
            assert_eq!(farm.plant_item(number).await.0, 200);
        }
        assert_eq!(farm.plant_item(112).await.0, 200);

        assert_eq!(farm.command("retry", &json!({"note": "Go."})).await.0, 200);

        farm.until_run_is("waiting").await;
        farm.until("triaging", true).await;
        farm.until_unread(&["Prefer S3."]).await;
        assert_eq!(farm.inbox_of(failed.into()).await, notices);
        assert_eq!(
            busy_farmhands(&farm.host).await.as_array().unwrap().len(),
            12
        );
        wait_for(|| farm.host.calls("claude").len() == 13).await;
        assert_eq!(farm.command_of(7, "pause", &json!({})).await.0, 200);
        farm.until_run_is("running").await;
        let busy = farmhands_by_item(&farm.host).await;
        assert_eq!((busy[&TRIAGED], busy.get(&112)), (5, None));
        farm.inbox_of(0).await;
        wait_for(|| farm.prompts().len() == 14).await;
        let resumed = &farm.host.calls("claude")[13];
        assert_eq!(option_value(resumed, "--resume").is_some(), !failed);
        let prompt = &farm.prompts()[13];
        assert!(prompt.contains("The dev's note:\nGo."), "{prompt}");
        assert!(prompt.contains("Prefer S3."), "{prompt}");
    }
}

#[tokio::test]
async fn two_runs_that_resume_at_once_never_share_the_last_farmhand() {
    let scenario = claimed_with_items(json!({"until": "/never"}), 100..112);
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;
    farm.until_agent_spoke(1).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    for number in 100..112 {
        assert_eq!(farm.plant_item(number).await.0, 200);
    }
    assert_eq!(farm.command_of(2, "pause", &json!({})).await.0, 200);

    let nothing = json!({});
    let other = farm.command_of(2, "retry", &nothing);
    let (one, other) = tokio::join!(farm.command("retry", &nothing), other);

    assert_eq!([one.0, other.0], [200, 200]);
    let numbers: BTreeSet<_> = farmhands_by_item(&farm.host).await.into_values().collect();
    assert_eq!(numbers.len(), 12);
    wait_for(|| farm.host.calls("claude").len() == 14).await;
    let sql = "SELECT count(*) FROM runs WHERE state = 'waiting'";
    let waiting: i64 = farm.db().query_row(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(waiting, 1);
}

/// `scenario` with the first reads of these work items too, which the dev holds already.
fn beside(mut scenario: Value, numbers: std::ops::Range<u64>) -> Value {
    let others = claimed_with_items(json!({}), numbers)["gh"].clone();
    let others = others.as_array().unwrap().clone();
    // The fake takes the first call that matches, so work item 41 stays as `scenario` has it.
    scenario["gh"].as_array_mut().unwrap().extend(others);
    scenario
}

async fn save_limit(host: &Host, limit: Value) -> (u16, Value) {
    let body = json!({ "farmhandLimit": limit });
    send(reqwest::Method::PUT, host, "/api/farmhand-limit", &body).await
}

/// Until these work items, and no others, have a farmhand.
async fn until_at_work(host: &Host, items: &[u64]) {
    let at_work = |snapshot: &Value| {
        let busy = snapshot["farm"]["farmhands"]["busy"].as_array().unwrap();
        let mut numbers: Vec<_> = busy.iter().map(|b| b["workItem"].as_u64()).collect();
        numbers.sort_unstable();
        numbers == items.iter().copied().map(Some).collect::<Vec<_>>()
    };
    snapshot_until(host, at_work).await;
}

impl TriageFarm {
    /// Work item 41 is nobody's seed, and another one has the only farmhand. Its run is the first.
    async fn full() -> TriageFarm {
        let seed = facts(&["needs-info"], &[]);
        let scenario = triage_scenario(seed, &[CLAIM, RELEASE], json!({"until": "/never"}));
        let farm = TriageFarm::start(&beside(scenario, 100..103)).await;
        assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
        assert_eq!(farm.plant_item(100).await.0, 200);
        farm.until_agents_started(1).await;
        farm
    }

    async fn stop_run(&self, run: u64) {
        let (status, body) = self.command_of(run, "stop", &json!({})).await;
        assert_eq!(status, 200, "{body}");
    }
}

fn stands_on_a_plot(poll: &Value) -> bool {
    poll["plots"].as_array().unwrap().contains(&json!(TRIAGED))
}

#[tokio::test]
async fn a_plant_at_the_limit_waits_in_the_seed_bag_and_starts_when_a_farmhand_is_free() {
    let farm = TriageFarm::full().await;

    let (status, body) = farm.plant().await;

    assert_eq!((status, body), (200, json!({"run": 2})));
    farm.until_run_is("waiting").await;
    let poll = farm.until("needs-info", true).await;
    assert!(!stands_on_a_plot(&poll), "{poll}");
    let run = &poll["runs"][TRIAGED.to_string()][0];
    assert_eq!(
        (&run["stage"], &run["stages"]),
        (&json!("triage"), &json!([]))
    );
    assert_eq!(farm.worktrees(), 1, "only the other one's");
    assert_eq!(farm.host.tracker_writes(), [""; 0]);
    let requested = "SELECT requested_at > 0 FROM runs WHERE id = 2";
    assert!(
        farm.db()
            .query_row(requested, [], |r| r.get::<_, bool>(0))
            .unwrap()
    );

    assert_eq!(farm.plant().await.0, 409, "a second Plant");
    assert_eq!(farm.command_of(2, "pause", &json!({})).await.0, 409);
    let (status, body) = remove(&farm.host, 1).await;
    assert_eq!(status, 409);
    let waits = format!("#{TRIAGED} has an unfinished run");
    assert!(body["error"].as_str().unwrap().contains(&waits), "{body}");

    farm.stop_run(1).await;

    let poll = farm.until("triaging", true).await;
    assert!(stands_on_a_plot(&poll), "{poll}");
    farm.until_run_is("running").await;
    assert_eq!(
        busy_farmhands(&farm.host).await,
        TriageFarm::farmhand(false)
    );
    assert_eq!(farm.host.tracker_writes(), [CLAIM]);
    farm.until_agents_started(2).await;
}

#[tokio::test]
async fn an_un_planted_seed_leaves_the_line_and_the_tracker_never_hears_of_it() {
    let farm = TriageFarm::full().await;
    assert_eq!(farm.plant().await.0, 200);
    assert_eq!(farm.plant_item(101).await.0, 200);

    farm.stop_run(2).await;

    farm.until_run_is("stopped").await;
    farm.until("needs-info", false).await;
    farm.stop_run(1).await;
    until_at_work(&farm.host, &[101]).await;
    farm.until_agents_started(2).await;
    farm.stop_run(3).await;
    until_at_work(&farm.host, &[]).await;
    assert_eq!(farm.host.tracker_writes(), [""; 0]);
    farm.inbox_of(0).await;

    assert_eq!(farm.plant().await.0, 200, "it can be planted again");
    farm.until_run_is("running").await;
}

/// Two projects with the same work items, which the dev holds, and one farmhand.
struct TwoProjects {
    farm: TriageFarm,
    _other: tempfile::TempDir,
}

impl TwoProjects {
    fn scenario() -> Value {
        with_widgets_too(claimed_with_items(json!({"until": "/never"}), 100..102))
    }

    async fn start() -> TwoProjects {
        let farm = TriageFarm::start(&TwoProjects::scenario()).await;
        let other = clone_with_origin(Some("https://github.com/acme/widgets.git"));
        git(
            other.path(),
            &["commit", "-q", "--allow-empty", "-m", "first"],
        );
        let url = "https://github.com/acme/widgets";
        assert_eq!(add_project(&farm.host, other.path(), url).await.0, 200);
        let local = farm.remote.path().to_str().unwrap();
        git(other.path(), &["remote", "set-url", "origin", local]);
        assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
        TwoProjects {
            farm,
            _other: other,
        }
    }

    async fn plant(&self, project: u64, number: u64) {
        let path = format!("/api/projects/{project}/work-items/{number}/triage");
        let settings = run_settings();
        let answer = send(reqwest::Method::POST, &self.farm.host, &path, &settings).await;
        assert_eq!(answer.0, 200, "{}", answer.1);
    }

    async fn until_the_farmhand_is_at(&self, project: u64, number: u64) {
        let is_there = |snapshot: &Value| {
            let busy = &snapshot["farm"]["farmhands"]["busy"][0];
            (&busy["project"], &busy["workItem"]) == (&json!(project), &json!(number))
        };
        snapshot_until(&self.farm.host, is_there).await;
    }
}

#[tokio::test]
async fn the_oldest_plant_goes_first_across_every_project() {
    let two = TwoProjects::start().await;
    two.plant(1, 100).await;
    two.farm.until_agents_started(1).await;
    two.plant(2, 101).await;
    two.plant(1, TRIAGED).await;
    two.plant(2, TRIAGED).await;

    for (ended, next) in [(1, (2, 101)), (2, (1, TRIAGED)), (3, (2, TRIAGED))] {
        two.farm.stop_run(ended).await;
        two.until_the_farmhand_is_at(next.0, next.1).await;
        two.farm.until_agents_started(ended as usize + 1).await;
    }
}

#[tokio::test]
async fn the_line_goes_on_in_its_order_after_a_restart_and_the_run_at_work_is_paused_first() {
    let mut two = TwoProjects::start().await;
    two.plant(1, TRIAGED).await;
    two.farm.until_agent_spoke(1).await;
    let session = two.farm.session(0);
    assert_eq!(two.farm.command("pause", &json!({})).await.0, 200);
    two.plant(1, 100).await;
    two.farm.until_agents_started(2).await;
    two.plant(2, TRIAGED).await;
    two.plant(1, 101).await;
    let resume = json!({"note": "Go."});
    assert_eq!(two.farm.command("retry", &resume).await.0, 200);
    two.farm.until_run_is("waiting").await;

    two.farm = two.farm.restarted(TwoProjects::scenario());

    two.until_the_farmhand_is_at(1, TRIAGED).await;
    two.farm.until_agents_started(1).await;
    let resumed = &two.farm.host.calls("claude")[0];
    assert_eq!(option_value(resumed, "--resume"), Some(&*session));
    assert!(two.farm.prompts()[0].contains("The dev's note:\nGo."));
    let notices = two.farm.inbox_of(1).await;
    assert_eq!(notices[0]["workItem"], 100, "the one at work");
    for (at, (ended, next)) in [(1, (2, TRIAGED)), (3, (1, 101))].into_iter().enumerate() {
        two.farm.stop_run(ended).await;
        two.until_the_farmhand_is_at(next.0, next.1).await;
        two.farm.until_agents_started(at + 2).await;
    }
}

#[tokio::test]
async fn a_retry_stage_goes_ahead_of_an_older_plant() {
    let farm = TriageFarm::full().await;
    farm.stop_run(1).await;
    assert_eq!(farm.plant().await.0, 200);
    farm.until_agents_started(2).await;
    assert_eq!(farm.command_of(2, "pause", &json!({})).await.0, 200);
    for number in [101, 102] {
        assert_eq!(farm.plant_item(number).await.0, 200);
    }
    until_at_work(&farm.host, &[101]).await;
    farm.until_agents_started(3).await;
    assert_eq!(farm.command_of(2, "retry", &json!({})).await.0, 200);
    farm.until_run_is("waiting").await;

    farm.stop_run(3).await;

    until_at_work(&farm.host, &[TRIAGED]).await;
    farm.until_agents_started(4).await;
    farm.stop_run(2).await;
    until_at_work(&farm.host, &[102]).await;
}

#[tokio::test]
async fn a_waiting_retry_stage_goes_back_to_paused_with_all_it_had() {
    let farm = TriageFarm::start(&claimed_with_items(json!({"result": null}), 100..102)).await;
    farm.plant().await;
    farm.until_paused().await;
    let notices = farm.inbox_of(1).await;
    assert_eq!(farm.feedback("Prefer S3.", false).await.0, 200);
    let live = claimed_with_items(json!({"until": "/never"}), 100..102);
    farm.host.script(&live);
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(2).await;
    let retry = async || farm.command("retry", &json!({})).await;
    assert_eq!(retry().await.0, 200);
    farm.until_run_is("waiting").await;
    assert_eq!(retry().await.0, 409, "it waits already");

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    farm.until_run_is("paused").await;
    farm.until("triaging", true).await;
    assert_eq!(farm.inbox_of(1).await, notices);
    farm.until_unread(&["Prefer S3."]).await;
    farm.stop_run(2).await;
    until_at_work(&farm.host, &[]).await;
    farm.until_run_is("paused").await;

    assert_eq!(farm.plant_item(101).await.0, 200);
    assert_eq!(retry().await.0, 200);
    farm.until_run_is("waiting").await;
    farm.stop_run(1).await;
    farm.until_run_is("stopped").await;
    farm.inbox_of(0).await;
    farm.stop_run(3).await;
    until_at_work(&farm.host, &[]).await;
}

impl TriageFarm {
    async fn until_not_started(&self, why: &str) {
        // A poll that failed before the scenario was there keeps a notice of its own until a good one.
        let alone = |s: &Value| {
            let inbox = s["inbox"].as_array().unwrap();
            inbox.len() == 1 && inbox[0]["reason"] == "not started"
        };
        let notice = snapshot_until(&self.host, alone).await["inbox"][0].clone();
        assert_eq!(notice["title"], "Run not started");
        assert_eq!(notice["workItem"], TRIAGED);
        assert_eq!(notice["actions"], json!(["dismiss"]));
        let body = notice["body"].as_str().unwrap();
        assert!(body.contains(why), "{notice}");
        self.until_run_is("stopped").await;
        let dismiss = format!("/api/inbox/{}/dismiss", notice["id"]);
        let answer = send(reqwest::Method::POST, &self.host, &dismiss, &json!({})).await;
        assert_eq!(answer.0, 200);
        self.inbox_of(0).await;
    }
}

#[tokio::test]
async fn a_waiting_seed_that_was_closed_or_taken_starts_nothing_and_says_why() {
    let mut closed = facts(&["needs-info"], &[]);
    closed["state"] = "CLOSED".into();
    closed["stateReason"] = "COMPLETED".into();
    let mut hidden = closed.clone();
    hidden["stateReason"] = "NOT_PLANNED".into();
    let taken = facts(&["needs-info"], &["someone-else"]);
    for (now, why) in [
        (closed, "it is done"),
        (hidden, "no longer on the board"),
        (taken, "assigned to someone-else"),
    ] {
        let farm = TriageFarm::full().await;
        assert_eq!(farm.plant().await.0, 200);
        assert_eq!(farm.plant_item(101).await.0, 200);
        let live = json!({"until": "/never"});
        let scenario = beside(triage_scenario(now, &[CLAIM], live), 100..102);
        farm.host.script(&scenario);

        farm.stop_run(1).await;

        farm.until_not_started(why).await;
        assert_eq!(farm.host.tracker_writes(), [""; 0]);
        until_at_work(&farm.host, &[101]).await;
    }
}

#[tokio::test]
async fn a_lower_limit_interrupts_nobody_and_a_higher_one_starts_who_waits() {
    let farm = TriageFarm::full().await;
    assert_eq!(farm.plant_item(101).await.0, 200);

    assert_eq!(save_limit(&farm.host, json!(2)).await.0, 200);

    until_at_work(&farm.host, &[100, 101]).await;
    farm.until_agents_started(2).await;
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant().await.0, 200);
    farm.until_run_is("waiting").await;
    assert_eq!(farm.host.calls("interrupt"), [json!(null); 0]);
    farm.stop_run(1).await;
    until_at_work(&farm.host, &[101]).await;
    farm.until_run_is("waiting").await;
    assert_eq!(farm.host.tracker_writes(), [""; 0], "still one at work");
    farm.stop_run(2).await;
    until_at_work(&farm.host, &[TRIAGED]).await;
    assert_eq!(busy_farmhands(&farm.host).await[0]["farmhand"], 0);
}

#[tokio::test]
async fn the_next_stage_of_a_run_waits_too_while_more_than_the_limit_are_at_work() {
    let farm = TriageFarm::start(&claimed_with_items(json!({"until": "/never"}), 100..102)).await;
    let held = farm.fake_file("verified");
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(1).await;
    farm.host.script(&beside(
        TriageFarm::held_scenario(json!({"verify": {"until": held}})),
        101..102,
    ));
    assert_eq!(farm.work().await.0, 200);
    farm.until_agents_started(2).await;
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(101).await.0, 200);

    std::fs::write(&held, "").unwrap();

    farm.until_run_is_at("waiting", "implement").await;
    farm.until("working", true).await;
    until_at_work(&farm.host, &[100]).await;
    assert_eq!(farm.command_of(2, "pause", &json!({})).await.0, 200);
    farm.until_run_is_at("paused", "implement").await;
    assert_eq!(farm.command_of(2, "retry", &json!({})).await.0, 200);
    farm.stop_run(1).await;
    farm.until_run_is("finished").await;
    until_at_work(&farm.host, &[101]).await;
}

#[tokio::test]
async fn a_run_with_more_farmhands_than_a_lower_limit_leaves_goes_on_ahead_of_every_plant() {
    let farm = TriageFarm::start(&claimed_with_items(json!({}), 100..102)).await;
    assert_eq!(save_limit(&farm.host, json!(3)).await.0, 200);
    let reviewed = farm.fake_file("reviewed");
    let stages = |triage| json!({"triage": triage, "review": {"until": reviewed}});
    let scenario = TriageFarm::held_scenario(stages(json!({"until": "/never"})));
    farm.host.script(&beside(scenario, 100..102));
    farm.work_with_reviewers(3).await;
    wait_for(|| farm.prompts_of("review").len() == 3).await;
    for number in [100, 101] {
        assert_eq!(farm.plant_item(number).await.0, 200);
    }
    assert_eq!(save_limit(&farm.host, json!(2)).await.0, 200);

    std::fs::write(&reviewed, "").unwrap();

    farm.until_run_is("finished").await;
    until_at_work(&farm.host, &[100, 101]).await;
}

#[tokio::test]
async fn un_plant_leaves_the_same_number_of_another_tracker_in_the_line() {
    let farm = TriageFarm::full().await;
    let seed = facts(&["needs-info"], &[]);
    let scenario = triage_scenario(seed, &[CLAIM, RELEASE], json!({"until": "/never"}));
    farm.host
        .script(&with_widgets_too(beside(scenario, 100..103)));
    assert_eq!(farm.plant().await.0, 200);
    let (clone, theirs) = (farm.clone.path(), "https://github.com/acme/widgets");
    git(clone, &["remote", "set-url", "origin", theirs]);
    assert_eq!(edit_project(&farm.host, 1, clone, theirs).await.0, 200);
    poll_until(&farm.host, |p| p["status"] == "ok").await;
    assert_eq!(farm.plant().await.0, 200);

    farm.stop_run(3).await;
    farm.stop_run(1).await;

    let notice = farm.inbox_of(1).await[0].clone();
    assert_eq!(notice["reason"], "not started", "{notice}");
}

#[tokio::test]
async fn a_waiting_resume_that_cannot_be_stored_shows_as_paused_again() {
    let farm = TriageFarm::full().await;
    farm.stop_run(1).await;
    assert_eq!(farm.plant().await.0, 200);
    farm.until_agents_started(2).await;
    assert_eq!(farm.command_of(2, "pause", &json!({})).await.0, 200);
    assert_eq!(farm.plant_item(101).await.0, 200);
    farm.until_agents_started(3).await;
    assert_eq!(farm.command_of(2, "retry", &json!({})).await.0, 200);
    farm.until_run_is("waiting").await;
    let broken = "CREATE TRIGGER broken BEFORE INSERT ON agents
         BEGIN SELECT RAISE(ABORT, 'disk I/O error'); END;";
    farm.db().execute_batch(broken).unwrap();

    assert_eq!(save_limit(&farm.host, json!(2)).await.0, 200);

    farm.until_run_is("paused").await;
}

#[tokio::test]
async fn reviewers_that_do_not_fit_start_as_farmhands_free_up_anywhere() {
    let others = claimed_with_items(json!({"until": "/never"}), 100..102);
    let farm = TriageFarm::start(&others).await;
    assert_eq!(save_limit(&farm.host, json!(2)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(1).await;
    let reviewed = farm.fake_file("reviewed");
    let stages = json!({"review": {"until": reviewed}});
    farm.host
        .script(&beside(TriageFarm::held_scenario(stages), 101..102));

    farm.work_with_reviewers(4).await;

    farm.until_agents_started(5).await;
    assert_eq!(farm.prompts_of("review").len(), 1);
    assert_eq!(farm.plant_item(101).await.0, 200);
    farm.stop_run(1).await;
    farm.until_agents_started(6).await;
    assert_eq!(farm.prompts_of("review").len(), 2);
    assert_eq!(save_limit(&farm.host, json!(3)).await.0, 200);
    farm.until_agents_started(7).await;
    assert_eq!(farm.prompts_of("review").len(), 3, "ahead of the Plant");
    farm.until_run_is("running").await;

    std::fs::write(&reviewed, "").unwrap();

    farm.until_run_is("finished").await;
    assert_eq!(farm.prompts_of("review").len(), 4);
    assert_eq!(
        farm.latest_run().await["stages"][3]["agents"],
        json!([5, 6, 7, 8])
    );
}

impl TriageFarm {
    /// The one finished run of work item 41 left its worktree, and the teardown is a skill. Another
    /// work item has the only farmhand, with run 2.
    async fn full_with_a_worktree() -> TriageFarm {
        let skill = json!({"worktreeTeardown": {"kind": "skill", "name": SETUP_SKILL}});
        let farm = TriageFarm::drafted(skill).await;
        assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
        farm.host
            .script(&claimed_with_items(json!({"until": "/never"}), 100..101));
        assert_eq!(farm.plant_item(100).await.0, 200);
        farm.until_agents_started(STAGES.len() + 1).await;
        farm
    }

    async fn until_teardown_is(&self, waiting: bool) -> Value {
        let state = json!({"tearingDown": true, "waiting": waiting});
        poll_until(&self.host, |p| p["worktrees"]["41"] == state).await
    }

    /// A teardown skill that removes the worktree once the file is there.
    fn teardown_held_by(&self, file: &str) -> Value {
        let clone = self.clone.path().display();
        let remove = format!("git -C '{clone}' worktree remove --force \"$PWD\"");
        json!({"teardown": {"until": self.fake_file(file), "run": remove}})
    }
}

#[tokio::test]
async fn a_teardown_skill_waits_its_turn_and_its_seed_stands_on_a_plot_until_it_ends() {
    let farm = TriageFarm::full_with_a_worktree().await;
    let seed = facts(&[], &[]);
    let stages = working(farm.teardown_held_by("go"));
    let scenario = beside(triage_scenario(seed, &[], stages), 100..102);
    farm.host.script(&scenario);
    let in_the_bag = |poll: &Value| {
        item(poll, TRIAGED).is_some_and(|w| w["state"] == "new") && !stands_on_a_plot(poll)
    };
    poll_until(&farm.host, in_the_bag).await;

    assert_eq!(farm.tear_down().await.0, 200);

    // The plots are settled a moment after the teardown is in the line.
    let waits_on_a_plot =
        |p: &Value| p["worktrees"]["41"]["waiting"] == true && stands_on_a_plot(p);
    let poll = poll_until(&farm.host, waits_on_a_plot).await;
    assert_eq!(item(&poll, TRIAGED).unwrap()["state"], "new");
    assert_eq!(farm.work().await.0, 409);
    assert_eq!(farm.tear_down().await.0, 409);
    assert_eq!(farm.plant_item(101).await.0, 200, "the younger request");
    farm.stop_run(2).await;
    until_at_work(&farm.host, &[TRIAGED]).await;
    let poll = farm.until_teardown_is(false).await;
    assert!(stands_on_a_plot(&poll), "{poll}");

    std::fs::write(farm.fake_file("go"), "").unwrap();

    poll_until(&farm.host, |p| in_the_bag(p) && p["worktrees"] == json!({})).await;
    until_at_work(&farm.host, &[101]).await;
}

#[tokio::test]
async fn a_teardown_that_waited_takes_the_entry_that_the_project_has_by_then() {
    let farm = TriageFarm::full_with_a_worktree().await;
    assert_eq!(farm.tear_down().await.0, 200);
    farm.until_teardown_is(true).await;
    let cleared = json!({ "worktreeTeardown": null });
    assert_eq!(farm.save_settings(cleared).await.0, 200);
    let agents = farm.prompts().len();

    farm.stop_run(2).await;

    wait_for(|| !farm.worktree().exists()).await;
    until_at_work(&farm.host, &[]).await;
    assert_eq!(farm.prompts().len(), agents);
}

#[tokio::test]
async fn a_clicked_teardown_that_waited_keeps_work_that_came_since_the_click() {
    let farm = TriageFarm::full_with_a_worktree().await;
    farm.host.script(&beside(
        triage_scenario(facts(&[], &[]), &[], working(farm.teardown_held_by("go"))),
        100..101,
    ));
    std::fs::write(farm.fake_file("go"), "").unwrap();
    std::fs::write(farm.worktree().join("agreed.md"), "").unwrap();
    assert_eq!(farm.tear_down().await.0, 200);
    farm.until_teardown_is(true).await;

    farm.stop_run(2).await;

    let work_comes_in = async {
        for n in 0..=u32::MAX {
            std::fs::write(farm.worktree().join(format!("new-{n}.md")), "mine").unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    };
    let notice = tokio::select! {
        notice = farm.teardown_notice() => notice,
        () = work_comes_in => unreachable!(),
    };
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("?? new-"), "{notice}");
    assert!(!body.contains("agreed.md"), "{notice}");
    until_at_work(&farm.host, &[]).await;
    poll_until(&farm.host, |p| p["worktrees"]["41"]["tearingDown"] == false).await;

    assert_eq!(farm.tear_down().await.0, 200);

    wait_for(|| !farm.worktree().exists()).await;
}

#[tokio::test]
async fn an_unasked_teardown_skill_waits_and_then_looks_for_unsaved_work_again() {
    for unsaved in [false, true] {
        let farm = TriageFarm::full_with_a_worktree().await;
        farm.squash_merge(farm.teardown_held_by("go"));
        std::fs::write(farm.fake_file("go"), "").unwrap();
        farm.until_teardown_is(true).await;
        farm.inbox_of(0).await;
        if unsaved {
            std::fs::write(farm.worktree().join("notes.md"), "mine").unwrap();
        }

        farm.stop_run(2).await;

        if unsaved {
            let notice = farm.teardown_notice().await;
            let body = notice["body"].as_str().unwrap();
            assert!(body.contains("?? notes.md"), "{notice}");
            assert!(farm.worktree().exists());
        } else {
            wait_for(|| !farm.worktree().exists()).await;
            farm.inbox_of(0).await;
        }
        until_at_work(&farm.host, &[]).await;
    }
}

#[tokio::test]
async fn an_unasked_teardown_that_waited_leaves_the_line_once_it_is_not_due_any_more() {
    for change in [
        "a new pull request",
        "only an old merge is left",
        "a failed poll",
        "the folder is gone",
        "the other project is removed",
        "the other project has a new Tracker URL",
    ] {
        let farm = TriageFarm::full_with_a_worktree().await;
        let web = farm.add_web().await;
        let old_merge = "INSERT INTO merges SELECT id, tracker_url, ?1, json_array(?2), 1
             FROM projects WHERE id = 1";
        let old = rusqlite::params![TRIAGED as i64, IN_ANOTHER_REPO];
        assert_eq!(farm.db().execute(old_merge, old), Ok(1));
        // Its own one and the old one are merged, and the open one counts for Web only.
        let mut due = farm.reopened_beside("OPEN");
        let nodes = &mut due["closedByPullRequestsReferences"]["nodes"];
        let mut old = nodes[0].clone();
        old["url"] = IN_ANOTHER_REPO.into();
        nodes.as_array_mut().unwrap().push(old);
        farm.show(due.clone());
        farm.until_teardown_is(true).await;
        let agents = farm.prompts().len();

        let mut changed = due.clone();
        let nodes = &mut changed["closedByPullRequestsReferences"]["nodes"];
        match change {
            "a new pull request" => {
                let mut new = nodes[0].clone();
                new["url"] = "https://github.com/acme/widgets/pull/4".into();
                new["state"] = "OPEN".into();
                nodes.as_array_mut().unwrap().push(new);
                farm.polled(&changed).await;
            }
            "only an old merge is left" => {
                nodes.as_array_mut().unwrap().remove(0);
                farm.polled(&changed).await;
            }
            "a failed poll" => {
                farm.host.script(&json!({}));
                poll_until(&farm.host, |p| p["status"] == "failed").await;
            }
            "the folder is gone" => {
                let folder = farm.worktree();
                let remove = ["worktree", "remove", "--force", folder.to_str().unwrap()];
                git(farm.clone.path(), &remove);
            }
            "the other project is removed" => {
                assert_eq!(remove(&farm.host, 2).await.0, 200);
            }
            _ => {
                let origin = "https://github.com/acme/web.git";
                git(web.path(), &["remote", "set-url", "origin", origin]);
                // To another tracker and back, in a spelling that is no call of the scenario, so that
                // each poll fails. A save that only respells the URL changes nothing.
                for url in ["https://github.com/acme/widgets", &OUR_URL.to_uppercase()] {
                    let (status, body) = edit_project(&farm.host, 2, web.path(), url).await;
                    assert_eq!(status, 200, "{body}");
                }
            }
        }
        farm.stop_run(2).await;

        let is_over = |s: &Value| {
            let worktree = &s["farm"]["polls"]["1"]["worktrees"][TRIAGED.to_string()];
            worktree["tearingDown"] != true
        };
        let snapshot = snapshot_until(&farm.host, is_over).await;
        let mut inbox = snapshot["inbox"].as_array().unwrap().iter();
        assert!(
            inbox.all(|n| n["reason"] != "teardown due"),
            "{change}: {snapshot}"
        );
        assert_eq!(farm.prompts().len(), agents, "{change}");
        until_at_work(&farm.host, &[]).await;
        if change == "the folder is gone" {
            continue;
        }
        assert!(farm.worktree().exists(), "{change}");

        due["closedByPullRequestsReferences"]["nodes"][1]["state"] = "MERGED".into();
        std::fs::write(farm.fake_file("go"), "").unwrap();
        let stages = working(farm.teardown_held_by("go"));
        farm.host.script(&triage_scenario(due, &[], stages));
        wait_for(|| !farm.worktree().exists()).await;
    }
}

#[tokio::test]
async fn a_teardown_that_waited_is_not_due_by_the_same_number_of_another_tracker() {
    let farm = TriageFarm::full_with_a_worktree().await;
    let merged = triage_scenario(merged(&farm.head_commit()), &[], working(json!({})));
    farm.host.script(&with_widgets_too(merged));
    farm.until_teardown_is(true).await;
    let (clone, theirs) = (farm.clone.path(), "https://github.com/acme/widgets");
    let their_run = format!(
        "CREATE TEMP TABLE their AS SELECT * FROM runs WHERE id = 1;
         UPDATE their SET id = NULL, tracker_url = '{theirs}';
         INSERT INTO runs SELECT * FROM their;
         INSERT INTO agents (run_id, stage, place, session_id)
             SELECT MAX(id), 'summary', 0, 'theirs' FROM runs;"
    );
    farm.db().execute_batch(&their_run).unwrap();
    let their_folder = worktree_in(clone, farm.data.path(), "work", (41, "acme-widgets"));
    std::fs::create_dir(&their_folder).unwrap();
    git(clone, &["remote", "set-url", "origin", theirs]);
    assert_eq!(edit_project(&farm.host, 1, clone, theirs).await.0, 200);
    let local = farm.remote.path().to_str().unwrap();
    git(clone, &["remote", "set-url", "origin", local]);
    poll_until(&farm.host, |p| p["status"] == "ok").await;

    farm.stop_run(2).await;

    let notice = farm.teardown_notice().await;
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("-1-acme-widgets is not a git"), "{body}");
    assert!(farm.worktree().exists());
}

/// An agent that shows nothing until it is paused.
fn silent(farm: &TriageFarm) -> Value {
    let replay = farm.host.fakes.path().join("silent");
    std::fs::write(&replay, r#"{"type":"result"}"#).unwrap();
    json!({"replay": replay, "until": "/never"})
}

#[tokio::test]
async fn a_pause_before_the_agent_began_sends_the_whole_prompt_again() {
    let farm = TriageFarm::claimed(json!({})).await;
    let scenario = |claude| triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    farm.host.script(&scenario(silent(&farm)));
    farm.plant().await;
    wait_for(|| farm.host.calls("stdin").len() == 1).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.inbox_of(0).await;
    let poll = farm.until("triaging", true).await;
    assert_eq!(poll["runs"][TRIAGED.to_string()][0]["interrupted"], true);

    farm.host.script(&scenario(json!({"until": "/never"})));
    let note = |text: &str| json!({ "note": text });
    assert_eq!(farm.command("retry", &note("Use S3.")).await.0, 200);
    farm.until_agent_spoke(2).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    farm.host.script(&scenario(silent(&farm)));
    assert_eq!(farm.command("retry", &note("Be brief.")).await.0, 200);
    wait_for(|| farm.prompts().len() == 3).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.host.script(&scenario(json!({"result": done()})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;

    let calls = farm.host.calls("claude");
    let session = option_value(&calls[1], "--session-id");
    assert!(session.is_some(), "the first session is empty");
    assert_ne!(session, option_value(&calls[0], "--session-id"));
    assert_eq!(option_value(&calls[2], "--resume"), session);
    assert_eq!(option_value(&calls[3], "--resume"), session);
    let prompts = farm.prompts();
    assert!(prompts[1].starts_with("/mattpocock-skills:triage"));
    assert!(prompts[1].contains("Use S3."));
    assert!(prompts[3].starts_with("Continue."));
    assert!(prompts[3].contains("Be brief."), "the note is not lost");
}

#[tokio::test]
async fn a_pause_after_the_stage_ended_badly_does_not_hide_why() {
    let error = json!({"type": "result", "subtype": "error_max_turns", "result": "No turns left."});
    let blocked = json!({"type": "result", "subtype": "success",
        "structured_output": {"status": "blocked", "summary": "No access."}});
    for (result, reason, body) in [
        (error, "failed", "No turns left."),
        (blocked, "blocked", "No access."),
    ] {
        let farm = TriageFarm::claimed(json!({})).await;
        let scenario =
            |claude| triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
        let replay = farm.host.fakes.path().join("replay");
        std::fs::write(&replay, format!("{result}\n{{\"type\":\"result\"}}")).unwrap();
        farm.host
            .script(&scenario(json!({"replay": replay, "stuck": true})));
        farm.plant().await;
        let log = farm.run_file("agent-1.jsonl");
        wait_for(|| std::fs::read_to_string(&log).is_ok_and(|l| l.contains("result"))).await;

        assert_eq!(farm.command("pause", &json!({})).await.0, 200);

        let notice = &farm.inbox_of(1).await[0];
        assert_eq!(notice["reason"], reason);
        assert!(notice["body"].as_str().unwrap().contains(body), "{notice}");
        farm.host.script(&scenario(json!({"result": done()})));
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);
        farm.until_run_is("finished").await;
        assert!(farm.prompts()[1].contains(body), "a fresh agent reads why");
    }
}

#[tokio::test]
async fn a_run_that_failed_before_there_were_notices_gets_a_fresh_agent() {
    let farm = TriageFarm::claimed(json!({"result": null})).await;
    farm.plant().await;
    farm.inbox_of(1).await;
    farm.db().execute("DELETE FROM inbox", []).unwrap();
    let poll = farm.until("triaging", true).await;
    assert_eq!(poll["runs"][TRIAGED.to_string()][0]["interrupted"], false);

    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    wait_for(|| farm.prompts().len() == 2).await;
    assert_eq!(
        option_value(&farm.host.calls("claude")[1], "--resume"),
        None
    );
    assert!(farm.prompts()[1].contains("This is a retry."));
}

#[tokio::test]
async fn stop_ends_a_running_run_and_releases_its_claim() {
    let seed = facts(&["ready-for-human"], &[]);
    let writes = [CLAIM, "--remove-label ready-for-human", RELEASE];
    let input = json!({"until": "/never"});
    let farm = TriageFarm::start(&triage_scenario(seed, &writes, input)).await;
    farm.plant().await;
    wait_for(|| !farm.host.calls("stdin").is_empty()).await;

    assert_eq!(farm.command("stop", &json!({})).await.0, 200);

    farm.until_run_is("stopped").await;
    farm.inbox_of(0).await;
    assert_eq!(farm.host.tracker_writes(), writes, "only the claim goes");
    assert_eq!(farm.worktrees(), 0);
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    assert_eq!(transcript(&farm.host).await.0, 200, "it stays");
    for command in ["pause", "stop", "retry"] {
        assert_eq!(farm.command(command, &json!({})).await.0, 409, "{command}");
    }
}

#[tokio::test]
async fn a_stop_from_a_page_of_another_site_leaves_the_run_going() {
    let input = json!({"until": "/never"});
    let writes = [CLAIM, RELEASE];
    let farm = TriageFarm::start(&triage_scenario(facts(&[], &[]), &writes, input)).await;
    farm.plant().await;
    wait_for(|| !farm.host.calls("stdin").is_empty()).await;

    let stop = format!("{}/api/runs/1/stop", farm.host.base);
    for site in ["cross-site", "same-site"] {
        // With the body that Stop takes, so that only the origin check can refuse it.
        let request = reqwest::Client::new().post(&stop).json(&json!({}));
        let res = request.header("Sec-Fetch-Site", site).send().await.unwrap();
        assert_eq!(res.status(), 403, "{site}");
    }

    let poll = poll_until(&farm.host, |_| true).await;
    let run = &poll["runs"][TRIAGED.to_string()][0];
    assert_eq!(run["state"], "running", "{run}");
    assert_eq!(farm.host.tracker_writes(), [CLAIM], "the claim stays");
}

#[tokio::test]
async fn stop_ends_a_paused_run_unless_its_claim_cannot_be_released() {
    let claude = json!({"result": null});
    let scenario = |writes: &[&str]| triage_scenario(facts(&[], &[]), writes, claude.clone());
    let farm = TriageFarm::start(&scenario(&[CLAIM])).await;
    farm.plant().await;
    let notice = farm.inbox_of(1).await;

    let (status, body) = farm.command("stop", &json!({})).await;

    assert_eq!(status, 502, "{body}");
    farm.until_run_is("paused").await;
    assert_eq!(farm.inbox_of(1).await, notice);
    assert_eq!(farm.worktrees(), 1);

    farm.host.script(&scenario(&[CLAIM, RELEASE]));
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    farm.until_run_is("stopped").await;
    farm.inbox_of(0).await;
    assert_eq!(farm.worktrees(), 0);
}

#[tokio::test]
async fn tracker_writes_switch_off_and_on_without_a_restart() {
    let seed = facts(&["ready-for-human"], &[]);
    let writes = [CLAIM, "--remove-label ready-for-human"];
    let input = json!({"result": done()});
    let farm = TriageFarm::start(&triage_scenario(seed, &writes, input)).await;
    let env_file = farm.host.fakes.path().join(".env");
    let runs = |count: usize| {
        poll_until(&farm.host, move |poll| {
            let runs = poll["runs"][TRIAGED.to_string()].as_array();
            runs.is_some_and(|r| r.len() == count && r[0]["state"] == "finished")
        })
    };
    let denies_comments = |spawn: usize| {
        let args = farm.host.calls("claude")[spawn]["claude"].clone();
        let rule = json!("Bash(gh issue comment *)");
        args.as_array().unwrap().contains(&rule)
    };

    std::fs::write(&env_file, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
    assert_eq!(farm.plant().await.0, 200);
    runs(1).await;
    assert_eq!(farm.host.tracker_writes(), [""; 0]);
    assert!(farm.prompts()[0].contains("Tracker writes are switched off"));
    assert!(denies_comments(0));

    std::fs::write(&env_file, "AGENTS_FARM_TRACKER_WRITES=on\n").unwrap();
    assert_eq!(farm.plant().await.0, 200);
    runs(2).await;
    assert_eq!(farm.host.tracker_writes(), writes);
    assert!(!farm.prompts()[1].contains("Tracker writes are switched off"));
    assert!(!denies_comments(1));
}

#[tokio::test]
async fn an_agent_that_ignores_the_stop_sequence_is_killed_with_its_children() {
    let farm = TriageFarm::claimed(json!({"stuck": true, "children": true})).await;
    farm.plant().await;
    let pids = farm.stuck_agent().await;

    let asked = std::time::Instant::now();
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    assert!(asked.elapsed() >= GRACE, "it got its grace period");
    assert_eq!(farm.host.calls("interrupt").len(), 1);
    farm.until_run_is("paused").await;
    wait_for(|| !pids.iter().any(is_alive)).await;
}

#[tokio::test]
async fn a_stop_wins_over_a_pause_that_still_waits_for_the_agent() {
    let farm = TriageFarm::claimed(json!({"stuck": true})).await;
    farm.plant().await;
    wait_for(|| !farm.host.calls("stdin").is_empty()).await;

    let nothing = json!({});
    let stop = async {
        wait_for(|| !farm.host.calls("interrupt").is_empty()).await;
        farm.command("stop", &nothing).await
    };
    let (paused, stopped) = tokio::join!(farm.command("pause", &nothing), stop);

    assert_eq!((paused.0, stopped.0), (200, 200), "{stopped:?}");
    farm.until_run_is("stopped").await;
    assert_eq!(farm.worktrees(), 0);
}

#[tokio::test]
async fn a_triage_that_got_done_but_kept_its_claim_says_so_on_retry() {
    let input = json!({"result": done()});
    let scenario = triage_scenario(facts(&[], &[]), &[CLAIM], input);
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;

    let notice = farm.inbox_of(1).await;
    let body = notice[0]["body"].as_str().unwrap();
    assert!(body.contains("got done"), "{body}");
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    wait_for(|| farm.prompts().len() == 2).await;
    let prompt = &farm.prompts()[1];
    assert!(prompt.contains(&format!("failed: {body}")), "{prompt}");
}

#[tokio::test]
async fn nothing_is_killed_when_an_agent_exits_by_itself() {
    let farm = TriageFarm::claimed(json!({"children": true, "result": null})).await;
    farm.plant().await;
    farm.until_run_is("paused").await;

    let children = farm.host.calls("child");

    assert_eq!(children.len(), 2);
    for child in children {
        assert!(is_alive(&child["child"]));
        let pid = child["child"].to_string();
        assert!(Command::new("kill").arg(pid).status().unwrap().success());
    }
}

/// A killed process that nobody has reaped yet counts as gone.
fn is_alive(pid: &Value) -> bool {
    let ps = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .output()
        .unwrap();
    let state = String::from_utf8(ps.stdout).unwrap();
    !state.trim().is_empty() && !state.starts_with('Z')
}

#[tokio::test]
async fn a_restart_closes_an_open_question_and_retry_asks_it_again_in_the_same_session() {
    let input = json!({"questions": [question("Which?", false)]});
    let asks = [request("ask", "AskUserQuestion", &input)];
    let farm = TriageFarm::asked(&asks).await;
    let lost = farm.inbox_of(1).await.remove(0);
    let session = farm.session(0);

    let farm = farm.restarted(json!({}));
    farm.script_agent(&asks);

    farm.restart_notice("triage", "retry").await;
    assert_eq!(farm.answer(&lost, &["One"]).await, 404);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    let asked_again = |s: &Value| s["inbox"][0]["kind"] == "question";
    let question = snapshot_until(&farm.host, asked_again).await["inbox"][0].clone();
    let agent = &farm.host.calls("claude")[0];
    assert_eq!(option_value(agent, "--resume"), Some(&*session));
    assert_eq!(farm.answer(&question, &["One"]).await, 200);
    farm.until("needs-info", false).await;
    assert_eq!(farm.worktrees(), 0);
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
        let claude = json!({"result": done(), "until": until});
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
        assert_eq!(poll["plots"], json!([TRIAGED]));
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
        let clone = farm.clone.path().canonicalize().unwrap();
        assert!(worktree.starts_with(clone.join(".claude/worktrees")));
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
        farm.until("ready-for-agent", false).await;

        // The plots are settled a moment after the run is stored as ended.
        poll_until(&farm.host, |p| p["plots"] == json!([null])).await;
        assert_eq!(busy_farmhands(&farm.host).await, json!([]));
        assert_eq!(farm.worktrees(), 0);
        assert!(!worktree.exists());
        assert_eq!(farm.host.tracker_writes(), start_writes, "the claim stays");
        assert_eq!(farm.host.calls("claude").len(), 1, "no working run follows");
    }
}

#[tokio::test]
async fn the_agent_gets_the_spec_s_command_and_prompt() {
    let scenario = triage_scenario(facts(&[], &[]), &[CLAIM, RELEASE], json!({}));
    let farm = TriageFarm::start(&scenario).await;
    farm.plant().await;
    wait_for(|| farm.run_file("agent-1.outcome.json").exists()).await;

    let spawn = &farm.host.calls("claude")[0];
    assert_eq!(spawn["nested"], Value::Null, "CLAUDECODE is gone");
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
    let settings: Value = serde_json::from_str(value("--settings")).unwrap();
    assert_eq!(
        settings,
        json!({"outputStyle": "Explanatory", "showThinkingSummaries": true})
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
        "Bash(git -C * push *)",
        "Bash(git push *--delete*)",
        "Bash(gh api *resolveReviewThread*)",
        "Bash(gh pr ready *)",
        "Bash(gh api *convertPullRequestToDraft*)",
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
    let outcome: Value = serde_json::from_str(&outcome).unwrap();
    assert_eq!(outcome["status"], "blocked");
    let result: Value = serde_json::from_str(recording.lines().last().unwrap()).unwrap();
    assert_eq!(outcome["summary"], result["structured_output"]["summary"]);
}

#[tokio::test]
async fn a_failed_run_start_write_starts_no_run_and_is_undone_since_it_can_have_gone_through() {
    let (untag, retag) = (
        "--remove-label ready-for-human",
        "--add-label ready-for-human",
    );
    for (writes, attempted) in [
        (vec![RELEASE], vec![CLAIM, RELEASE]),
        (
            vec![CLAIM, RELEASE, retag],
            vec![CLAIM, untag, RELEASE, retag],
        ),
    ] {
        let seed = facts(&["ready-for-human"], &[]);
        let farm = TriageFarm::start(&triage_scenario(seed, &writes, json!({}))).await;

        let (status, body) = farm.plant().await;

        assert_eq!(status, 502, "{body}");
        assert!(body["error"].as_str().unwrap().contains("unscripted call"));
        let poll = farm.until("ready-for-human", false).await;
        assert_eq!(poll["plots"], json!([null]));
        assert_eq!(farm.host.tracker_writes(), attempted);
        assert_eq!(busy_farmhands(&farm.host).await, json!([]));
        assert_eq!(farm.worktrees(), 0);
        assert!(farm.host.calls("claude").is_empty());
    }
}

#[tokio::test]
async fn a_run_start_write_that_lands_and_never_answers_is_taken_back() {
    for (hanging, attempted) in [
        ("--add-assignee", vec![CLAIM, RELEASE]),
        ("--remove-label", vec![CLAIM, UNREADY, RELEASE, RETAG]),
    ] {
        let seed = facts(&["ready-for-agent"], &[]);
        let scenario = triage_scenario(seed, &START_WRITES, json!({}));
        let mut farm = TriageFarm::start(&scenario).await;
        farm.kill_the_factory();
        farm.host = Host::start_with_env(farm.data.path(), scenario, &[TRACKER_TIMEOUT]);
        poll_until(&farm.host, |p| p["status"] == "ok").await;
        farm.host.hang_after("gh", hanging);

        let answer = farm.start_run("work", &run_settings()).await;

        assert_eq!(answer, (502, json!({ "error": TIMED_OUT })));
        assert_eq!(farm.host.tracker_writes(), attempted);
    }
}

const GIT_TIMEOUT: (&str, u64) = ("AGENTS_FARM_GIT_TIMEOUT_MS", 3000);
const GIT_TIMED_OUT: &str = "git gave no answer within 3s, so the factory ended it";

#[tokio::test]
async fn a_run_start_whose_fetch_never_answers_fails_and_leaves_nothing_behind() {
    let seed = facts(&["ready-for-agent"], &[]);
    let scenario = triage_scenario(seed, &START_WRITES, json!({}));
    let mut farm = TriageFarm::start(&scenario).await;
    farm.kill_the_factory();
    farm.host = Host::start_with_env(farm.data.path(), scenario, &[GIT_TIMEOUT]);
    poll_until(&farm.host, |p| p["status"] == "ok").await;
    farm.silence_the_remote();

    let answer = farm.start_run("work", &run_settings()).await;

    let fetches = Sleepers(farm.pids_of_fetches());
    assert_eq!(answer, (502, json!({ "error": GIT_TIMED_OUT })));
    assert_eq!(fetches.0.len(), 1);
    wait_for(|| !fetches.0.iter().any(is_alive)).await;
    farm.until("ready-for-agent", false).await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    assert_eq!(farm.host.tracker_writes(), [""; 0]);
    assert!(!farm.has_a_trace_of_the_start());
}

#[tokio::test]
async fn a_triage_with_no_ready_tag_releases_only_the_claim_the_run_made() {
    for (assignees, writes) in [(vec![], vec![CLAIM, RELEASE]), (vec!["kurokeita"], vec![])] {
        let seed = facts(&["needs-info"], &assignees);
        let claude = json!({"result": done()});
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
        json!({}),
        json!({"result": {"structured_output": {"status": "failed", "summary": "x"}}}),
        json!({"result": {"structured_output": null}}),
        json!({"result": {"is_error": true}}),
        json!({"result": null, "exit": 1}),
    ] {
        let scenario = triage_scenario(facts(&[], &[]), &[CLAIM, RELEASE], claude.clone());
        let farm = TriageFarm::start(&scenario).await;

        farm.plant().await;

        farm.until_paused().await;
        assert_eq!(
            farm.host.tracker_writes(),
            [CLAIM],
            "the claim holds: {claude}"
        );
        assert_eq!(farm.worktrees(), 1, "the worktree stays: {claude}");
        assert_eq!(farm.plant().await.0, 409);

        drop(farm.host);
        // As in a file from before a pause freed the farmhand.
        let db = rusqlite::Connection::open(farm.data.path().join("agents_farm.sqlite")).unwrap();
        db.execute("UPDATE agents SET farmhand = 0", []).unwrap();
        let restarted = Host::start(farm.data.path());
        assert_eq!(busy_farmhands(&restarted).await, json!([]), "{claude}");
    }
}

#[tokio::test]
async fn a_failed_or_blocked_stage_raises_a_notice_and_retry_stage_starts_a_fresh_agent() {
    for reason in ["failed", "blocked"] {
        let scenario = |claude| triage_scenario(facts(&[], &[]), &[CLAIM, RELEASE], claude);
        let ended = json!({"status": reason, "summary": "No access to the **logs**."});
        let farm =
            TriageFarm::start(&scenario(json!({"result": {"structured_output": ended}}))).await;
        farm.plant().await;

        let entries = farm.inbox_of(1).await;

        let entry = &entries[0];
        assert_eq!(
            *entry,
            json!({
                "id": entry["id"], "createdAt": entry["createdAt"],
                "kind": "notice", "project": 1, "workItem": TRIAGED,
                "run": 1, "stage": "triage", "agent": 1,
                "title": format!("Run paused: triage {reason}"),
                "body": "No access to the **logs**.",
                "reason": reason, "actions": ["retry", "stop"],
            })
        );
        farm.until_paused().await;
        let first = farm.host.calls("claude")[0].clone();
        let left = Path::new(first["cwd"].as_str().unwrap()).join("notes.txt");
        std::fs::write(&left, "uncommitted").unwrap();

        farm.host
            .script(&scenario(json!({"until": left, "result": done()})));
        let note = json!({"note": "The logs are in S3."});
        assert_eq!(farm.command("retry", &note).await.0, 200);

        farm.inbox_of(0).await;
        farm.until("new", false).await;
        let calls = farm.host.calls("claude");
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[1]["cwd"], first["cwd"]);
        let session = option_value(&calls[1], "--session-id").expect("a session of its own");
        assert_ne!(option_value(&calls[0], "--session-id"), Some(session));
        assert_eq!(option_value(&calls[1], "--resume"), None);
        let prompts = farm.prompts();
        assert!(prompts[1].starts_with(&prompts[0]), "{}", prompts[1]);
        let added = &prompts[1][prompts[0].len()..];
        assert!(added.contains(&format!("{reason}: No access to the **logs**.")));
        assert!(added.contains("The logs are in S3."));
        assert_eq!(farm.host.tracker_writes(), [CLAIM, RELEASE]);
        assert_eq!(farm.command("retry", &json!({})).await.0, 409, "it ended");
    }
}

#[tokio::test]
async fn a_triage_without_its_skill_is_killed_at_once_and_retry_stage_checks_again() {
    let skill = "mattpocock-skills:triage";
    let farm = TriageFarm::claimed(json!({})).await;
    let seed = || facts(&["needs-info"], &["kurokeita"]);
    let claude = json!({"replay": farm.recording_with_skills(&["simplify"]), "stuck": true, "children": true});
    farm.host.script(&triage_scenario(seed(), &[], claude));
    assert_eq!(farm.plant().await.0, 200, "nothing is checked up front");

    let entry = farm.inbox_of(1).await.remove(0);

    assert_eq!(entry["reason"], "missing skill");
    assert_eq!(entry["title"], "Run paused: triage missing skill");
    assert_eq!(entry["actions"], json!(["retry", "stop"]));
    let body = entry["body"].as_str().unwrap();
    assert!(body.contains(skill), "{body}");
    farm.until_paused().await;
    let children = farm.host.calls("child");
    assert_eq!(children.len(), 2);
    let mut pids: Vec<_> = children.iter().map(|c| c["child"].clone()).collect();
    pids.push(farm.host.calls("claude")[0]["pid"].clone());
    wait_for(|| !pids.iter().any(is_alive)).await;
    assert_eq!(farm.host.calls("interrupt").len(), 0);
    let log = std::fs::read_to_string(farm.run_file("agent-1.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 1, "the init event was its last");
    let outcome = std::fs::read(farm.run_file("agent-1.outcome.json")).unwrap();
    assert_eq!(
        serde_json::from_slice::<Value>(&outcome).unwrap(),
        json!({"status": "failed", "summary": body})
    );

    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    let again = farm.inbox_of(1).await.remove(0);
    assert_eq!(
        (&again["reason"], &again["agent"]),
        (&"missing skill".into(), &2.into())
    );

    let claude = json!({"replay": farm.recording_with_skills(&[skill]), "result": done()});
    farm.host.script(&triage_scenario(seed(), &[], claude));
    farm.until_run_is("paused").await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.inbox_of(0).await;
    farm.until_run_is("finished").await;
    let calls = farm.host.calls("claude");
    assert_eq!(calls.len(), 3);
    assert_eq!(option_value(&calls[2], "--resume"), None);
}

#[tokio::test]
async fn a_pause_before_the_skills_are_known_raises_no_notice() {
    let farm = TriageFarm::claimed(json!({})).await;
    let replay = farm.recording_with_skills(&[]);
    let recorded = std::fs::read_to_string(&replay).unwrap();
    let starting = json!({"type": "system", "subtype": "hook_started"});
    std::fs::write(&replay, format!("{starting}\n{recorded}")).unwrap();
    let claude = json!({"replay": replay, "delay": 500, "stuck": true});
    let seed = facts(&["needs-info"], &["kurokeita"]);
    farm.host.script(&triage_scenario(seed, &[], claude));
    farm.plant().await;
    wait_for(|| farm.host.calls("stdin").len() == 1).await;

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    farm.until_run_is("paused").await;
    let log = std::fs::read_to_string(farm.run_file("agent-1.jsonl")).unwrap();
    assert!(log.contains(r#""subtype":"init""#), "it came in the end");
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn agent_events_reach_the_event_stream() {
    let claude = json!({"result": done()});
    let farm = TriageFarm::claimed(claude).await;
    let mut stream = EventStream::open(&farm.host).await;

    farm.plant().await;

    let events = read_to_stage_end(&mut stream).await;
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
async fn a_reader_too_slow_for_the_stream_hears_that_it_missed_events() {
    let folder = tempfile::tempdir().unwrap();
    let replay = folder.path().join("replay");
    // More than the sockets and the host's own queue hold for a reader that waits.
    let text = "x".repeat(10_000);
    let line =
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}});
    let end = json!({"type": "result", "subtype": "success"});
    std::fs::write(
        &replay,
        format!("{line}\n").repeat(2_500) + &end.to_string(),
    )
    .unwrap();
    let farm = TriageFarm::claimed(json!({"replay": replay, "result": done()})).await;
    let mut slow = EventStream::open(&farm.host).await;

    farm.plant().await;
    wait_for(|| farm.run_file("agent-1.outcome.json").exists()).await;

    slow.find(|name, _| (name == "missed").then_some(())).await;
}

#[tokio::test]
async fn plant_refuses_what_triage_cannot_take() {
    for seed in [
        facts(&["ready-for-agent"], &[]),
        facts(&[], &["someone"]),
        facts(&["needs-info"], &["someone"]),
        json!({"state": "CLOSED", "stateReason": "COMPLETED"}),
    ] {
        let farm = TriageFarm::start(&triage_scenario(seed, &[], json!({}))).await;
        let (status, body) = farm.plant().await;
        assert_eq!(status, 409, "{body}");
        assert!(farm.host.tracker_writes().is_empty());
        assert_eq!(farm.worktrees(), 0);
    }
}

#[tokio::test]
async fn plant_refuses_a_request_another_site_can_send() {
    let farm = TriageFarm::start(&triage_scenario(facts(&[], &[]), &[CLAIM], json!({}))).await;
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
    let claude = json!({"result": done()});
    let farm = TriageFarm::start(&triage_scenario(facts(&[], &[]), &[CLAIM], claude)).await;

    assert_eq!(farm.plant().await.0, 200);

    wait_for(|| farm.host.tracker_writes() == [CLAIM, RELEASE]).await;
    farm.until_paused().await;
    assert_eq!(farm.worktrees(), 1);
}

#[tokio::test]
async fn plant_replaces_a_leftover_worktree() {
    for registered in [true, false] {
        let claude = json!({"result": done()});
        let farm = TriageFarm::claimed(claude).await;
        let left = worktree_in(farm.clone.path(), farm.data.path(), "triage", OUR_ITEM);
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

async fn transcript(host: &Host) -> (u16, Value) {
    let res = reqwest::get(format!("{}/api/agents/1/transcript", host.base))
        .await
        .unwrap();
    (res.status().as_u16(), res.json().await.unwrap())
}

fn lines_and_events(from: &[Value]) -> Vec<(u64, Value)> {
    from.iter()
        .filter(|e| e["event"]["type"] != "activity")
        .map(|e| (e["line"].as_u64().unwrap(), e["event"].clone()))
        .collect()
}

#[tokio::test]
async fn a_transcript_opened_late_holds_what_the_stream_carried() {
    let claude = json!({"result": done()});
    let farm = TriageFarm::claimed(claude).await;
    assert_eq!(transcript(&farm.host).await.0, 404);
    let mut stream = EventStream::open(&farm.host).await;
    farm.plant().await;
    let live = read_to_stage_end(&mut stream).await;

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
    let second: Value = second.await.unwrap().json().await.unwrap();
    let run = |id: i64, last_event_at: &Value| {
        json!({"id": id, "stage": "triage", "state": "finished",
            "interrupted": false, "lastEventAt": last_event_at, "port": null, "feedback": [],
            "stages": [{"stage": "triage", "agents": [id]}], "reviewers": 0,
            "browserChecks": false, "rework": false})
    };
    let runs = json!({TRIAGED.to_string():
        [run(2, &second["lastEventAt"]), run(1, &loaded["lastEventAt"])]});
    let poll = farm.until("needs-info", false).await;
    assert_eq!(poll["runs"], runs, "newest first");
    let farm = farm.restarted(json!({}));
    let poll = poll_until(&farm.host, |p| p["status"] == "failed").await;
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
        json!({"type": "stream_event", "event": {
            "type": "content_block_delta", "delta": {"type": "text_delta", "text": text}}})
    };
    let lines = [
        token("Hel"),
        token("lo"),
        json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "Hello"}]}}),
        token("Next"),
        json!({"type": "result", "subtype": "success"}),
    ];
    std::fs::write(&replay, lines.map(|l| l.to_string()).join("\n")).unwrap();
    let claude = json!({"replay": replay, "result": done(), "until": until});
    let farm = TriageFarm::claimed(claude).await;
    farm.plant().await;
    wait_for(|| {
        std::fs::read_to_string(farm.run_file("agent-1.jsonl"))
            .is_ok_and(|log| log.contains("Next") && log.ends_with('\n'))
    })
    .await;

    let (_, loaded) = transcript(&farm.host).await;

    assert_eq!(
        loaded["events"],
        json!([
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
    let claude = json!({"result": null, "exit": 1});
    let farm = TriageFarm::claimed(claude).await;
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
        let mut scenario = triage_scenario(facts, &[], json!({}));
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
        async move { send(reqwest::Method::POST, host, &path, &json!({})).await }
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

/// Of a run without reviewers.
const STAGES: [&str; 5] = ["verify", "implement", "simplify", "draft-pr", "summary"];
const PULL_REQUEST: &str = "https://github.com/kurokeita/agents_farm/pull/7";
const BRANCH: &str = "feat/41-detail-pane-with-live-transcript";
const UNREADY: &str = "--remove-label ready-for-agent";

/// A `claude` whose every stage ends done with a summary of its own. `stages` changes that.
fn working(stages: Value) -> Value {
    let mut all = json!({});
    let others = ["setup", "rework", "fix", "push", "teardown"];
    for stage in others.into_iter().chain(STAGES) {
        let summary = format!("What {stage} found.");
        all[stage] = json!({"outcome": {"status": "done", "summary": summary}});
    }
    all["draft-pr"]["outcome"]["pullRequest"] = PULL_REQUEST.into();
    for stage in ["review", "judge"] {
        all[stage] = found(json!([]));
    }
    for stage in ["browser-check", "final-browser-check"] {
        let seen = json!([criterion(
            "The pane opens",
            true,
            &format!("{stage} saw it.")
        )]);
        all[stage] = browser_outcome("done", seen);
    }
    for (stage, fields) in stages.as_object().unwrap() {
        let fields = fields.as_object().unwrap().clone();
        let all = all.as_object_mut().unwrap();
        let stage = all.entry(stage).or_insert(json!({}));
        stage.as_object_mut().unwrap().extend(fields);
    }
    json!({"result": {"structured_output": null}, "stages": all})
}

fn stage_list(count: i64) -> Value {
    let agents = STAGES.iter().zip(1..=count);
    agents
        .map(|(stage, agent)| json!({"stage": stage, "agents": [agent]}))
        .collect()
}

fn browser_outcome(status: &str, criteria: Value) -> Value {
    let summary = "What the check found.";
    json!({"outcome": {"status": status, "summary": summary, "criteria": criteria}})
}

fn criterion(text: &str, passed: bool, reason: &str) -> Value {
    json!({"criterion": text, "passed": passed, "reason": reason})
}

/// How a reviewer or the Judge ends.
fn found(findings: Value) -> Value {
    let outcome = json!({"status": "done", "summary": "Looked.", "findings": findings});
    json!({"result": {"structured_output": outcome}})
}

fn finding(title: &str) -> Value {
    let body = format!("{title} goes wrong.");
    json!({"title": title, "file": "src/runs.rs", "line": 7, "body": body})
}

fn scored(title: &str, score: u8, verdict: &str) -> Value {
    let mut finding = finding(title);
    finding["score"] = score.into();
    finding["verdict"] = verdict.into();
    finding["reason"] = format!("Why {title} has {score}.").into();
    finding
}

impl TriageFarm {
    /// The dev holds the work item already and no agent works on it.
    async fn held(stages: Value) -> TriageFarm {
        TriageFarm::start(&TriageFarm::held_scenario(stages)).await
    }

    fn held_scenario(stages: Value) -> Value {
        triage_scenario(facts(&[], &["kurokeita"]), &[RELEASE], working(stages))
    }

    async fn work(&self) -> (u16, Value) {
        self.start_run("work", &run_settings()).await
    }

    async fn work_with_reviewers(&self, count: u64) {
        let mut settings = run_settings();
        settings["reviewerCount"] = count.into();
        let (status, body) = self.start_run("work", &settings).await;
        assert_eq!(status, 200, "{body}");
    }

    fn prompts_of(&self, stage: &str) -> Vec<String> {
        let named = format!("You are the {stage} agent of a factory run");
        let prompts = self.prompts().into_iter();
        prompts.filter(|prompt| prompt.contains(&named)).collect()
    }

    async fn until_agents_started(&self, count: usize) {
        wait_for(|| self.host.calls("stdin").len() >= count).await;
        assert_eq!(self.host.calls("claude").len(), count);
    }

    /// Saving a project needs its github.com origin back for a moment.
    async fn save_settings(&self, settings: Value) -> (u16, Value) {
        let origin = |url: &str| git(self.clone.path(), &["remote", "set-url", "origin", url]);
        let url = "https://github.com/kurokeita/agents_farm";
        let mut body = project_body(self.clone.path(), url);
        body.as_object_mut()
            .unwrap()
            .extend(settings.as_object().unwrap().clone());
        origin(url);
        let answer = send(reqwest::Method::PUT, &self.host, "/api/projects/1", &body).await;
        origin(self.remote.path().to_str().unwrap());
        answer
    }

    async fn until_agent_spoke(&self, agent: i64) {
        let log = self.run_file(&format!("agent-{agent}.jsonl"));
        // It comes after the first tool call. The thinking before that arrives empty.
        let answered = "tool_result";
        wait_for(|| std::fs::read_to_string(&log).is_ok_and(|l| l.contains(answered))).await;
    }

    fn has_branch(&self, name: &str) -> bool {
        !git(self.clone.path(), &["branch", "--list", name]).is_empty()
    }

    fn fake_file(&self, name: &str) -> String {
        self.host.fakes.path().join(name).display().to_string()
    }
}

#[tokio::test]
async fn a_planted_work_item_goes_through_every_stage_to_a_draft_pull_request() {
    let seed = facts(&["ready-for-agent"], &[]);
    let farm = TriageFarm::start(&triage_scenario(seed.clone(), &[], json!({}))).await;
    let [begin, finish, greeting] = ["begin", "finish", "greeting"].map(|f| farm.fake_file(f));
    let commit = "git -c user.name=t -c user.email=t@example.com commit -q -m 'feat: built'";
    let build = format!(
        "echo \"$GREETING\" > {greeting}; echo x > built.txt && git add built.txt && {commit}"
    );
    let open = format!(
        "git push -q -u origin {BRANCH} && gh pr create --draft && mv {} {}",
        farm.fake_file("drafted.json"),
        farm.fake_file("scenario.json"),
    );
    let claude = working(json!({
        "verify": {"until": begin},
        "implement": {"run": build},
        "draft-pr": {"run": open},
        "summary": {"until": finish},
    }));
    let drafted = triage_scenario(drafted(&["kurokeita"]), &[], claude.clone());
    std::fs::write(farm.fake_file("drafted.json"), drafted.to_string()).unwrap();
    let mut ready = triage_scenario(seed, &[CLAIM, UNREADY], claude);
    ready["gh"]
        .as_array_mut()
        .unwrap()
        .push(json!({"args": ["pr", "create", "--draft"]}));
    farm.host.script(&ready);
    let settings = json!({
        "qualityGateCommands": ["pnpm lint", "cargo test"],
        "environmentVariables": [{"name": "GREETING", "value": "hello = you"}],
    });
    assert_eq!(farm.save_settings(settings).await.0, 200);

    let (status, body) = farm.work().await;

    assert_eq!(status, 200, "{body}");
    farm.until("working", true).await;
    assert_eq!(
        busy_farmhands(&farm.host).await,
        TriageFarm::farmhand(false)
    );
    let later = json!({
        "qualityGateCommands": ["make later"],
        "environmentVariables": [{"name": "GREETING", "value": "later"}],
    });
    assert_eq!(farm.save_settings(later).await.0, 200);
    std::fs::write(&begin, "").unwrap();

    // The pull request is there while the run still goes on.
    let newest = |poll: &Value| poll["runs"][TRIAGED.to_string()][0].clone();
    poll_until(&farm.host, |p| newest(p)["stage"] == "summary").await;
    let run = newest(&farm.until("drafted", true).await);
    assert_eq!(run["state"], "running");
    assert_eq!(run["stages"], stage_list(5));
    std::fs::write(&finish, "").unwrap();
    farm.until("drafted", false).await;
    farm.until_run_is("finished").await;

    let agents = farm.host.calls("claude");
    let models: Vec<_> = agents.iter().map(|a| option_value(a, "--model")).collect();
    let expected = ["opus", "sonnet", "sonnet", "sonnet", "sonnet"].map(Some);
    assert_eq!(models, expected);
    let sessions: std::collections::BTreeSet<_> = agents
        .iter()
        .map(|a| option_value(a, "--session-id").expect("a session of its own"))
        .collect();
    assert_eq!(sessions.len(), 5);
    for agent in &agents {
        assert_eq!(agent["cwd"], agents[0]["cwd"]);
        assert_eq!(option_value(agent, "--effort"), None);
        let args = agent["claude"].as_array().unwrap();
        for denied in ["Edit", "Write", "Bash(git push *)"] {
            assert!(!args.contains(&json!(denied)), "{denied}");
        }
        for denied in ["*:**", "* main", "* main *", "* refs/heads/*"] {
            let rule = format!("Bash(git push {denied})");
            assert!(args.contains(&json!(rule)), "{rule}");
        }
    }
    let greeted = std::fs::read_to_string(&greeting).unwrap();
    assert_eq!(
        greeted, "hello = you\n",
        "the run keeps what it started with"
    );

    let prompts = farm.prompts();
    for (place, stage) in STAGES.iter().enumerate() {
        let prompt = &prompts[place];
        let has = |text: &str| assert!(prompt.contains(text), "{stage} lacks {text}: {prompt}");
        has(&format!("You are the {stage} agent of a factory run"));
        has(
            "The run start already approved this run's branch, commits and push. Never ask before a commit.",
        );
        has("Merge a pull request.");
        has(&format!("agent-{}.report.json", place + 1));
        if let Some(before) = place.checked_sub(1) {
            has(&format!("What {} found.", STAGES[before]));
        }
        let gated = ["implement", "simplify"].contains(stage);
        assert_eq!(prompt.contains("  pnpm lint\n  cargo test\n"), gated);
        assert!(!prompt.contains("make later"));
    }
    assert!(prompts[1].starts_with("/mattpocock-skills:implement "));
    assert!(prompts[1].contains("do not call the code-review skill"));
    assert!(prompts[2].starts_with("/simplify "));
    assert!(prompts[3].contains("Fixes kurokeita/agents_farm#41"));
    assert!(prompts[4].contains(PULL_REQUEST));

    assert_eq!(farm.host.tracker_writes(), [CLAIM, UNREADY]);
    assert_eq!(farm.host.calls("gh").len(), 3, "one pull request");
    let pushed = git(farm.remote.path(), &["log", "--format=%s", BRANCH]);
    assert_eq!(pushed, "feat: built\nfirst");
    assert_eq!(farm.worktrees(), 1);
    assert!(farm.has_branch(BRANCH));
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));

    let entry = farm.inbox_of(1).await.remove(0);
    assert_eq!(entry["reason"], "run finished");
    assert_eq!(entry["title"], "Run finished");
    assert_eq!(entry["body"], "What summary found.");
    assert_eq!(entry["actions"], json!(["dismiss"]));
    let path = format!("/api/inbox/{}/dismiss", entry["id"]);
    let dismiss = async || send(reqwest::Method::POST, &farm.host, &path, &json!({})).await;
    assert_eq!(dismiss().await.0, 200);
    farm.inbox_of(0).await;
    assert_eq!(dismiss().await.0, 409);
}

#[tokio::test]
async fn every_stage_gets_the_settings_that_the_run_started_with() {
    let farm = TriageFarm::held(json!({})).await;
    let begin = farm.fake_file("begin");
    let to_fix = found(json!([scored("At 80", 80, "confirmed")]));
    let claude = json!({"verify": {"until": begin}, "judge": to_fix});
    farm.host.script(&TriageFarm::held_scenario(claude));
    let offered = json!({"instructionFiles": ["AGENTS.md", "docs/style.md", "docs/api.md"]});
    assert_eq!(farm.save_settings(offered).await.0, 200);
    let settings = json!({
        "reviewerCount": 5,
        "browserChecks": false,
        "judging": {"model": "fable", "effort": "xhigh"},
        "doing": {"model": "haiku", "effort": null},
        "instructionFiles": ["AGENTS.md", "docs/api.md"],
    });

    let (status, body) = farm.start_run("work", &settings).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(farm.save_settings(json!({})).await.0, 200);
    let mut defaults = starting_defaults();
    defaults["judging"] = json!({"model": "sonnet", "effort": "low"});
    defaults["doing"] = json!({"model": "opus", "effort": "max"});
    let path = "/api/run-defaults";
    let (status, body) = send(reqwest::Method::PUT, &farm.host, path, &defaults).await;
    assert_eq!(status, 200, "{body}");
    std::fs::write(&begin, "").unwrap();
    farm.until_run_is("finished").await;
    let agents = farm.host.calls("claude");
    let options: Vec<_> = agents
        .iter()
        .map(|a| (option_value(a, "--model"), option_value(a, "--effort")))
        .collect();
    let (judging, doing) = ((Some("fable"), Some("xhigh")), (Some("haiku"), None));
    let [review, judge] = [vec![judging; 5], vec![judging]];
    let expected = [vec![judging, doing, doing], review, judge, vec![doing; 3]];
    assert_eq!(options, expected.concat());
    for prompt in farm.prompts() {
        assert!(
            prompt.contains("\n- AGENTS.md\n- docs/api.md\n"),
            "{prompt}"
        );
        assert!(!prompt.contains("docs/style.md"), "{prompt}");
    }
}

#[tokio::test]
async fn a_retry_after_a_restart_still_has_the_settings_of_its_run() {
    let failed = json!({"structured_output": {"status": "failed", "summary": "No luck."}});
    let farm = TriageFarm::claimed(json!({"result": failed})).await;
    let offered = json!({"instructionFiles": ["AGENTS.md"]});
    assert_eq!(farm.save_settings(offered).await.0, 200);
    let mut settings = run_settings();
    settings["judging"] = json!({"model": "haiku", "effort": "low"});
    settings["instructionFiles"] = json!(["AGENTS.md"]);
    assert_eq!(farm.start_run("triage", &settings).await.0, 200);
    farm.until_paused().await;
    let seed = facts(&["needs-info"], &["kurokeita"]);
    let scenario = triage_scenario(seed, &[], json!({"result": done()}));

    let farm = farm.restarted(scenario);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    let agent = &farm.host.calls("claude")[0];
    assert_eq!(option_value(agent, "--model"), Some("haiku"));
    assert_eq!(option_value(agent, "--effort"), Some("low"));
    let prompt = &farm.prompts()[0];
    assert!(prompt.starts_with("/mattpocock-skills:triage "), "{prompt}");
    assert!(prompt.contains("\n- AGENTS.md\n"), "{prompt}");
}

#[tokio::test]
async fn a_run_start_refuses_settings_that_cannot_be_and_writes_nothing() {
    let seed = facts(&["ready-for-agent"], &[]);
    let farm = TriageFarm::start(&triage_scenario(seed, &[CLAIM, UNREADY], json!({}))).await;
    for (field, refused) in [
        ("reviewerCount", json!(6)),
        ("browserChecks", json!(true)),
        ("instructionFiles", json!(["AGENTS.md"])),
    ] {
        let mut settings = run_settings();
        settings[field] = refused;
        let (status, body) = farm.start_run("work", &settings).await;
        assert_eq!(status, 400, "{field}: {body}");
    }
    assert!(farm.host.tracker_writes().is_empty());
    assert_eq!(farm.worktrees(), 0);
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
}

impl TriageFarm {
    /// Saves a project whose remote has the folders `apps/api` and `apps/web`, with a list of them.
    async fn in_a_monorepo(self, besides: Value) -> TriageFarm {
        let clone = self.clone.path();
        for folder in ["apps/api", "apps/web"] {
            std::fs::create_dir_all(clone.join(folder)).unwrap();
            std::fs::write(clone.join(folder).join("README.md"), "").unwrap();
        }
        git(clone, &["add", "apps"]);
        git(clone, &["commit", "-q", "-m", "apps"]);
        git(clone, &["push", "-q", "origin", "HEAD:main"]);
        let mut settings = json!({"workingDirectories": [".", "apps/api", "apps/web"]});
        let more = besides.as_object().unwrap().clone();
        settings.as_object_mut().unwrap().extend(more);
        let (status, body) = self.save_settings(settings).await;
        assert_eq!(status, 200, "{body}");
        self
    }
}

/// `run_settings` of a run in `apps/web`, with `apps/api` added.
fn in_web_with_api() -> Value {
    let mut settings = run_settings();
    settings["startDirectory"] = "apps/web".into();
    settings["addedDirectories"] = json!(["apps/api"]);
    settings
}

fn added_directories(call: &Value) -> Vec<&str> {
    let args = call["claude"].as_array().unwrap();
    let pairs = args.windows(2).filter(|pair| pair[0] == "--add-dir");
    pairs.map(|pair| pair[1].as_str().unwrap()).collect()
}

fn assert_in_web_with_api(call: &Value, worktree: &Path) {
    assert_eq!(call["cwd"], worktree.join("apps/web").to_str().unwrap());
    let api = worktree.join("apps/api");
    assert_eq!(added_directories(call).last(), api.to_str().as_ref());
    assert_eq!(call["loadsAdded"], "1");
}

#[tokio::test]
async fn every_stage_starts_in_the_chosen_directory_and_gets_the_added_ones() {
    let to_fix = found(json!([scored("At 80", 80, "confirmed")]));
    let farm = TriageFarm::held(json!({"judge": to_fix})).await;
    let setup = json!({"kind": "skill", "name": SETUP_SKILL});
    let besides = json!({"worktreeSetup": setup, "instructionFiles": ["AGENTS.md"]});
    let farm = farm.in_a_monorepo(besides).await;
    let mut settings = in_web_with_api();
    settings["reviewerCount"] = 1.into();
    settings["instructionFiles"] = json!(["AGENTS.md"]);

    let (status, body) = farm.start_run("work", &settings).await;

    assert_eq!(status, 200, "{body}");
    farm.until_run_is("finished").await;
    let worktree = farm.worktree();
    let calls = farm.host.calls("claude");
    let (setup, stages) = calls.split_first().unwrap();
    assert_eq!(setup["cwd"], worktree.to_str().unwrap());
    assert_eq!(setup["loadsAdded"], Value::Null);
    assert_eq!(added_directories(setup).len(), 1, "only the run folder");
    assert_eq!(stages.len(), 8);
    for call in stages {
        assert_in_web_with_api(call, &worktree);
        let read_only = call["claude"].as_array().unwrap().contains(&json!("Edit"));
        let added = added_directories(call);
        assert_eq!(added.len(), if read_only { 1 } else { 2 });
        assert!(read_only || added[0].ends_with("runs/1"), "{added:?}");
    }
    let root = format!("the root of your worktree, {}.", worktree.display());
    for stage in STAGES {
        let prompt = farm.prompts_of(stage).remove(0);
        assert!(prompt.contains(&root), "{prompt}");
    }
}

#[tokio::test]
async fn a_run_without_working_directories_starts_at_the_root_of_its_worktree() {
    let farm = TriageFarm::held(json!({})).await;

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("finished").await;
    for call in farm.host.calls("claude") {
        assert_eq!(call["cwd"], farm.worktree().to_str().unwrap());
        assert_eq!(call["loadsAdded"], Value::Null);
        assert!(!added_directories(&call).iter().any(|d| d.contains("apps")));
    }
}

#[tokio::test]
async fn a_missing_directory_pauses_the_run_which_keeps_its_choice_over_a_restart() {
    for missing in ["apps/web", "apps/api"] {
        let farm = TriageFarm::held(json!({})).await;
        let farm = farm.in_a_monorepo(json!({})).await;
        let clone = farm.clone.path();
        git(clone, &["rm", "-q", "-r", missing]);
        git(clone, &["commit", "-q", "-m", "without it"]);
        git(clone, &["push", "-q", "origin", "HEAD:main"]);

        assert_eq!(farm.start_run("work", &in_web_with_api()).await.0, 200);

        farm.until_run_is("paused").await;
        let notice = farm.inbox_of(1).await.remove(0);
        let body = notice["body"].as_str().unwrap();
        assert!(body.contains(&format!("folder {missing} does")), "{body}");
        let note = json!({"note": "Use S3."});
        assert_eq!(farm.command("retry", &note).await.0, 200);
        farm.until_run_is("paused").await;
        assert!(farm.host.calls("claude").is_empty());

        assert_eq!(farm.save_settings(json!({})).await.0, 200);
        let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
        let worktree = farm.worktree();
        std::fs::create_dir_all(worktree.join(missing)).unwrap();
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);

        farm.until_run_is("finished").await;
        for call in farm.host.calls("claude") {
            assert_in_web_with_api(&call, &worktree);
        }
        let prompt = farm.prompts().remove(0);
        assert!(prompt.contains("Use S3."), "the note is lost: {prompt}");
    }
}

#[tokio::test]
async fn a_resume_without_its_folder_keeps_the_session_and_the_devs_note() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    let farm = farm.in_a_monorepo(json!({})).await;
    assert_eq!(farm.start_run("triage", &in_web_with_api()).await.0, 200);
    farm.until_agent_spoke(1).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_run_is("paused").await;
    let worktree = worktree_in(farm.clone.path(), farm.data.path(), "triage", OUR_ITEM);
    let notes = ["Use S3.", "Be brief."];
    for (folder, note) in [worktree.join("apps/web"), worktree].iter().zip(notes) {
        let away = folder.with_extension("away");
        std::fs::rename(folder, &away).unwrap();
        assert_eq!(farm.command("retry", &json!({"note": note})).await.0, 200);
        farm.until_run_is("paused").await;
        std::fs::rename(&away, folder).unwrap();
    }
    assert_eq!(farm.host.calls("claude").len(), 1);

    let seed = facts(&["needs-info"], &["kurokeita"]);
    let scenario = triage_scenario(seed, &[], json!({"result": done()}));
    farm.host.script(&scenario);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    let calls = farm.host.calls("claude");
    let session = option_value(&calls[0], "--session-id");
    assert!(session.is_some());
    assert_eq!(option_value(&calls[1], "--resume"), session);
    let prompt = farm.prompts().remove(1);
    assert!(prompt.starts_with("Continue."), "{prompt}");
    for note in notes {
        assert!(prompt.contains(note), "{note} is lost: {prompt}");
    }
}

#[tokio::test]
async fn a_waiting_plant_keeps_a_directory_that_has_left_the_list() {
    let farm = TriageFarm::full().await.in_a_monorepo(json!({})).await;
    let (status, body) = farm.start_run("triage", &in_web_with_api()).await;
    assert_eq!(status, 200, "{body}");
    farm.until_run_is("waiting").await;
    assert_eq!(farm.save_settings(json!({})).await.0, 200);
    let seed = facts(&["needs-info"], &[]);
    let scenario = triage_scenario(seed, &[CLAIM], json!({"until": "/never"}));

    let farm = farm.restarted(beside(scenario, 100..103));

    farm.until_agents_started(1).await;
    let worktree = worktree_in(farm.clone.path(), farm.data.path(), "triage", OUR_ITEM);
    assert_in_web_with_api(&farm.host.calls("claude")[0], &worktree);
}

#[tokio::test]
async fn a_fix_starts_in_the_chosen_directory() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let farm = farm.in_a_monorepo(json!({})).await;
    for folder in ["apps/api", "apps/web"] {
        std::fs::create_dir_all(farm.worktree().join(folder)).unwrap();
    }
    let before = farm.host.calls("claude").len();

    let rows = json!([{"thread": {"id": "a"}}]);
    farm.fixes(&in_web_with_api(), rows, "").await;

    farm.until_run_is("finished").await;
    let calls = farm.host.calls("claude");
    assert!(calls.len() > before);
    for call in &calls[before..] {
        assert_in_web_with_api(call, &farm.worktree());
    }
}

#[tokio::test]
async fn a_run_start_refuses_directories_that_the_project_does_not_offer() {
    let seed = facts(&["ready-for-agent"], &[]);
    let farm = TriageFarm::start(&triage_scenario(seed, &[CLAIM, UNREADY], json!({}))).await;
    let farm = farm.in_a_monorepo(json!({})).await;
    for (start, added, named) in [
        (json!("scripts"), json!([]), "scripts is not"),
        (json!("apps/web"), json!(["../x"]), "../x is not"),
        (Value::Null, json!(["scripts"]), "scripts is not"),
        (Value::Null, json!([]), "Choose where the agents start"),
        (json!("apps/web"), json!(["apps/web"]), "start in apps/web"),
    ] {
        let mut settings = run_settings();
        settings["startDirectory"] = start;
        settings["addedDirectories"] = added;
        for command in ["triage", "work"] {
            let (status, body) = farm.start_run(command, &settings).await;
            assert_eq!(status, 400, "{body}");
            assert!(body["error"].as_str().unwrap().contains(named), "{body}");
        }
    }
    assert!(farm.host.tracker_writes().is_empty());
    assert_eq!(farm.worktrees(), 0);
}

#[tokio::test]
async fn a_failed_write_at_a_working_run_s_start_leaves_nothing_behind() {
    for (writes, attempted) in [
        (vec![RELEASE], vec![CLAIM, RELEASE]),
        (
            vec![CLAIM, RELEASE, RETAG],
            vec![CLAIM, UNREADY, RELEASE, RETAG],
        ),
    ] {
        let seed = facts(&["ready-for-agent"], &[]);
        let scenario = triage_scenario(seed, &writes, working(json!({})));
        let farm = TriageFarm::start(&scenario).await;

        let (status, body) = farm.work().await;

        assert_eq!(status, 502, "{body}");
        let poll = farm.until("ready-for-agent", false).await;
        assert_eq!(poll["runs"], json!({}));
        assert_eq!(farm.host.tracker_writes(), attempted);
        assert_eq!(busy_farmhands(&farm.host).await, json!([]));
        assert_eq!(farm.worktrees(), 0);
        assert!(!farm.has_branch(BRANCH));
        assert!(farm.host.calls("claude").is_empty());
    }
}

#[tokio::test]
async fn a_failed_worktree_cut_takes_back_only_what_it_made() {
    use std::os::unix::fs::PermissionsExt;
    let farm = TriageFarm::held(json!({})).await;
    let hook = farm.clone.path().join(".git/hooks/post-checkout");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    // On macOS an older modification time takes the creation time of the folder back with it.
    std::fs::write(&hook, "#!/bin/sh\ntouch -t 202001010000 .\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, PermissionsExt::from_mode(0o755)).unwrap();

    assert_eq!(farm.work().await.0, 502);

    assert_eq!(farm.worktrees(), 0);
    assert!(!farm.has_branch(BRANCH));
    farm.inbox_of(0).await;
    let poll = poll_until(&farm.host, |_| true).await;
    assert_eq!(poll["runs"], json!({}), "the dialog has the error");

    std::fs::remove_file(&hook).unwrap();
    git(farm.clone.path(), &["branch", BRANCH]);
    assert_eq!(farm.work().await.0, 502);
    assert!(
        farm.has_branch(BRANCH),
        "a branch from before may hold work"
    );

    git(farm.clone.path(), &["branch", "-D", BRANCH]);
    assert_eq!(farm.work().await.0, 200);
}

#[tokio::test]
async fn a_run_keeps_the_repo_it_started_with_when_the_clone_gets_another_origin() {
    let gate = tempfile::tempdir().unwrap();
    let until = gate.path().join("go");
    let farm = TriageFarm::held(json!({"verify": {"until": until}})).await;
    assert_eq!(farm.work().await.0, 200);
    let clone = farm.clone.path();
    let origin = |url: &str| git(clone, &["remote", "set-url", "origin", url]);
    origin("https://github.com/acme/fork");
    let url = "https://github.com/kurokeita/agents_farm";
    let (status, body) = edit_project(&farm.host, 1, clone, url).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(
        body["project"]["repoUrl"], "https://github.com/acme/fork",
        "{body}"
    );
    origin(farm.remote.path().to_str().unwrap());

    std::fs::write(&until, "").unwrap();

    farm.until_run_is("finished").await;
    let draft = &farm.prompts()[3];
    assert!(draft.contains("--repo kurokeita/agents_farm "), "{draft}");
}

#[tokio::test]
async fn start_work_takes_up_a_work_item_that_has_no_agent() {
    let held = facts(&["bug"], &["kurokeita"]);
    let claude = working(json!({"verify": {"until": "/never"}}));
    let farm = TriageFarm::start(&triage_scenario(held, &[], claude)).await;
    git(farm.clone.path(), &["config", "user.name", "Ada Lovelace"]);
    let template = json!({"branchNameTemplate": "{user}/{kind}/{id}"});
    assert_eq!(farm.save_settings(template).await.0, 200);
    farm.until("working", false).await;

    let (status, body) = farm.work().await;

    assert_eq!(status, 200, "{body}");
    farm.until("working", true).await;
    let mut farmhand = TriageFarm::farmhand(false);
    farmhand[0]["planted"] = false.into();
    assert_eq!(busy_farmhands(&farm.host).await, farmhand);
    assert!(farm.has_branch("ada-lovelace/fix/41"));
    assert_eq!(farm.host.tracker_writes(), [""; 0]);
    assert_eq!(farm.work().await.0, 409, "it has an agent now");
}

#[tokio::test]
async fn a_working_run_refuses_what_is_not_ready_for_it() {
    for item in [
        facts(&["needs-info"], &[]),
        facts(&["ready-for-agent"], &["octocat"]),
        drafted(&["kurokeita"]),
    ] {
        let scenario = triage_scenario(item.clone(), &[], working(json!({})));
        let farm = TriageFarm::start(&scenario).await;

        assert_eq!(farm.work().await.0, 409, "{item}");

        assert_eq!(farm.worktrees(), 0);
        assert_eq!(farm.host.tracker_writes(), [""; 0]);
    }
}

#[tokio::test]
async fn a_working_stage_that_did_not_get_done_pauses_and_only_it_is_retried() {
    let failed = json!({"status": "failed", "summary": "The gate is red."});
    let no_link = json!({"status": "done", "summary": "Opened it."});
    let blank_link = json!({"status": "done", "summary": "Tried.", "pullRequest": ""});
    for (place, outcome, reason) in [
        (3, blank_link, "no link to the pull request"),
        (1, failed, "The gate is red."),
        (1, Value::Null, "the agent wrote no outcome file"),
        (1, json!({"status": "great"}), "is not valid"),
        (3, no_link, "no link to the pull request"),
    ] {
        let stage = STAGES[place];
        let farm = TriageFarm::held(json!({stage: {"outcome": outcome}})).await;
        assert_eq!(farm.work().await.0, 200);

        let entry = farm.inbox_of(1).await.remove(0);
        assert_eq!(entry["title"], format!("Run paused: {stage} failed"));
        assert!(entry["body"].as_str().unwrap().contains(reason), "{entry}");
        let poll = farm.until("working", true).await;
        let run = &poll["runs"][TRIAGED.to_string()][0];
        assert_eq!(run["stages"], stage_list(place as i64 + 1));

        farm.host.script(&TriageFarm::held_scenario(json!({})));
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);
        farm.until_run_is("finished").await;

        let prompts = farm.prompts();
        assert_eq!(prompts.len(), STAGES.len() + 1);
        let retried = &prompts[place + 1];
        assert!(retried.contains(&format!("You are the {stage} agent")));
        assert!(retried.contains(&format!("What {} found.", STAGES[place - 1])));
        assert!(retried.contains(reason), "{retried}");
        assert!(retried.contains(&format!("agent-{}.report.json", place + 2)));
    }
}

#[tokio::test]
async fn a_working_stage_without_its_skill_pauses_and_a_stage_with_no_skill_is_not_checked() {
    for (place, skill) in [(1, "mattpocock-skills:implement"), (2, "simplify")] {
        let stage = STAGES[place];
        let farm = TriageFarm::held(json!({})).await;
        let bare = json!({"replay": farm.recording_with_skills(&[])});
        let stages = json!({"verify": bare, "draft-pr": bare, "summary": bare});
        let mut lacking = stages.clone();
        let others = ["mattpocock-skills:triage", "mattpocock-skills:other"];
        lacking[stage] = json!({"replay": farm.recording_with_skills(&others)});
        farm.host.script(&TriageFarm::held_scenario(lacking));
        assert_eq!(farm.work().await.0, 200);

        let entry = farm.inbox_of(1).await.remove(0);

        assert_eq!(entry["reason"], "missing skill");
        assert_eq!(entry["stage"], stage);
        assert!(entry["body"].as_str().unwrap().contains(skill), "{entry}");
        farm.until_run_is("paused").await;
        assert_eq!(farm.host.calls("claude").len(), place + 1);

        farm.host.script(&TriageFarm::held_scenario(stages));
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);
        farm.until_run_is("finished").await;
        assert_eq!(farm.host.calls("claude").len(), STAGES.len() + 1);
    }
}

#[tokio::test]
async fn reviewers_work_at_once_and_what_they_find_is_fixed_or_parked() {
    let seed = facts(&["ready-for-agent"], &[]);
    let farm = TriageFarm::start(&triage_scenario(seed.clone(), &[], json!({}))).await;
    let [reviewed, judged] = ["reviewed", "judged"].map(|f| farm.fake_file(f));
    let mut judge = found(json!([
        scored("At 49", 49, "unchecked"),
        scored("At 50", 50, "confirmed"),
        scored("At 79", 79, "confirmed"),
        scored("At 80", 80, "confirmed"),
        scored("Refuted at 90", 90, "refuted"),
        scored("Left at 95", 95, "confirmed"),
    ]));
    judge["until"] = judged.clone().into();
    let fixed = json!({"status": "done", "summary": "What fix found.", "fixes": [
        {"finding": 4, "fixed": true},
        {"finding": 6, "fixed": false, "reason": "The dev has to decide."},
        {"finding": "4"},
    ]});
    let checked = json!({"status": "done", "summary": "Still to do.", "findings": ["A note."]});
    let claude = working(json!({
        "verify": {"outcome": checked},
        "review": {"until": reviewed},
        "review-1": found(json!([finding("First")])),
        "review-2": found(json!([finding("Second")])),
        "judge": judge,
        "fix": {"outcome": fixed},
    }));
    let ready = triage_scenario(seed, &[CLAIM, UNREADY], claude);
    farm.host.script(&ready);
    let gates = json!({"qualityGateCommands": ["pnpm lint", "cargo test"]});
    assert_eq!(farm.save_settings(gates).await.0, 200);

    farm.work_with_reviewers(3).await;

    farm.until_agents_started(6).await;
    let farmhand = |number: u64, planted: bool| {
        json!({"farmhand": number, "project": 1, "workItem": TRIAGED,
            "waitingOnDev": false, "planted": planted})
    };
    let reviewers = [farmhand(0, true), farmhand(1, false), farmhand(2, false)];
    assert_eq!(busy_farmhands(&farm.host).await, json!(reviewers));
    let review = farm.latest_run().await["stages"][3].clone();
    assert_eq!(review, json!({"stage": "review", "agents": [4, 5, 6]}));
    assert_eq!(farm.feedback("Mind the cache.", false).await.0, 200);
    farm.until_unread(&["Mind the cache."]).await;
    std::fs::write(&reviewed, "").unwrap();

    farm.until_run_is_at("running", "judge").await;
    let left = TriageFarm::farmhand(false);
    assert_eq!(busy_farmhands(&farm.host).await, left);
    std::fs::write(&judged, "").unwrap();
    farm.until_run_is("finished").await;

    let calls = farm.host.calls("claude");
    let sessions: BTreeSet<_> = calls
        .iter()
        .map(|call| option_value(call, "--session-id").expect("a session of its own"))
        .collect();
    assert_eq!(sessions.len(), 10);
    for (place, call) in calls.iter().enumerate() {
        assert_eq!(call["cwd"], calls[0]["cwd"]);
        let args = call["claude"].as_array().unwrap();
        for denied in ["Edit", "Write"] {
            let is_denied = args.contains(&json!(denied));
            assert_eq!(is_denied, (3..=6).contains(&place), "{denied} at {place}");
        }
    }
    let reviews = farm.prompts_of("review");
    assert_eq!(reviews.len(), 3);
    for number in 1..=3 {
        let named = format!("You are reviewer {number} of 3.");
        assert_eq!(reviews.iter().filter(|p| p.contains(&named)).count(), 1);
    }
    for review in &reviews {
        assert!(review.starts_with("/code-review high "), "{review}");
        assert!(!review.contains("Mind the cache."), "{review}");
    }
    let first = std::fs::read(farm.run_file("agent-4.outcome.json")).unwrap();
    let first: Value = serde_json::from_slice(&first).unwrap();
    assert_eq!(first["findings"], json!([finding("First")]));

    let has = |prompt: &str, text: &str| assert!(prompt.contains(text), "no {text}: {prompt}");
    let judge = &farm.prompts_of("judge")[0];
    has(judge, "What simplify found.");
    has(judge, "0 of the 3 reviewers did not get done");
    has(judge, "First goes wrong.");
    has(judge, "Second goes wrong.");
    assert!(!judge.contains("Mind the cache."), "{judge}");
    let fix = &farm.prompts_of("fix")[0];
    has(fix, "Mind the cache.");
    has(fix, "At 80 goes wrong.");
    has(fix, "Left at 95 goes wrong.");
    has(fix, "  pnpm lint\n  cargo test\n");
    for parked in ["At 49", "At 50", "At 79", "Refuted at 90"] {
        assert!(!fix.contains(parked), "{parked}: {fix}");
    }
    has(&farm.prompts_of("draft-pr")[0], "What fix found.");
    let summary = &farm.prompts_of("summary")[0];
    has(
        summary,
        "At 49 (src/runs.rs:7), score 49, unchecked: Why At 49 has 49.",
    );
    has(summary, "At 50 (src/runs.rs:7), score 50, confirmed: ");
    has(summary, "At 79 (src/runs.rs:7), score 79, confirmed: ");
    has(
        summary,
        "Refuted at 90 (src/runs.rs:7), score 90, refuted: ",
    );
    has(summary, "score 95, confirmed: The dev has to decide.");
    assert!(!summary.contains("At 80"), "{summary}");
}

fn lost() -> Value {
    let outcome = json!({"status": "failed", "summary": "Lost my way.", "findings": []});
    json!({"result": {"structured_output": outcome}})
}

#[tokio::test]
async fn one_failed_reviewer_holds_nothing_up_and_with_nothing_to_fix_there_is_no_fix_stage() {
    let simplified = json!({"status": "done", "summary": "Ran biome check --fix twice."});
    let stages = json!({"simplify": {"outcome": simplified}, "review-2": lost()});
    let farm = TriageFarm::held(stages).await;

    farm.work_with_reviewers(3).await;

    farm.until_run_is("finished").await;
    let review = &farm.prompts_of("review")[0];
    assert!(
        review.contains("Ran biome check `--fix` twice."),
        "{review}"
    );
    let reached = farm.reached().await;
    assert_eq!(reached[3..], ["review", "judge", "draft-pr", "summary"]);
    let judge = &farm.prompts_of("judge")[0];
    let told = "1 of the 3 reviewers did not get done";
    assert!(judge.contains(told), "{judge}");
    let summary = &farm.prompts_of("summary")[0];
    let told = "1 of the run's 3 reviewers did not get done";
    assert!(summary.contains(told), "{summary}");
}

#[tokio::test]
async fn what_fix_did_before_a_retry_still_counts_as_fixed() {
    let fix = |status: &str, finding: u8| {
        let fixes = json!([{"finding": finding, "fixed": true, "reason": "In a commit."}]);
        json!({"outcome": {"status": status, "summary": "Fixed one.", "fixes": fixes}})
    };
    let judged = ["First", "Second"].map(|title| scored(title, 90, "confirmed"));
    let judge = found(json!(judged));
    let farm = TriageFarm::held(json!({"judge": judge, "fix": fix("failed", 1)})).await;
    farm.work_with_reviewers(1).await;
    farm.until_run_is("paused").await;

    let retried = TriageFarm::held_scenario(json!({"fix": fix("done", 2)}));
    farm.host.script(&retried);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    let summary = &farm.prompts_of("summary")[0];
    assert!(!summary.contains("score 90"), "{summary}");
}

#[tokio::test]
async fn a_run_pauses_when_every_reviewer_fails_and_retry_stage_starts_them_all_again() {
    let farm = TriageFarm::held(json!({"review": lost()})).await;
    farm.work_with_reviewers(2).await;

    let entry = farm.inbox_of(1).await.remove(0);

    assert_eq!(entry["title"], "Run paused: review failed");
    let body = "Every reviewer failed:\n- Lost my way.\n- Lost my way.";
    assert_eq!(entry["body"], body);
    farm.until_run_is("paused").await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));

    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    let reviews = farm.prompts_of("review");
    let retried = reviews.iter().filter(|p| p.contains("Lost my way."));
    assert_eq!((reviews.len(), retried.count()), (4, 2));
    assert_eq!(
        farm.latest_run().await["stages"][3]["agents"],
        json!([6, 7])
    );
    let load = async |agent: i64| -> Value {
        let url = format!("{}/api/agents/{agent}/transcript", farm.host.base);
        reqwest::get(url).await.unwrap().json().await.unwrap()
    };
    let before = load(5).await["events"].clone();
    assert_eq!(load(7).await["earlier"], before, "none of the other's");
}

#[tokio::test]
async fn a_pause_reaches_every_reviewer_and_resume_goes_on_with_the_unfinished_ones() {
    let hangs = json!({"until": "/never"});
    let farm = TriageFarm::held(json!({
        "review-1": found(json!([finding("Kept")])),
        "review-2": hangs,
        "review-3": hangs,
    }))
    .await;
    farm.work_with_reviewers(3).await;
    farm.until_agent_spoke(5).await;
    farm.until_agent_spoke(6).await;
    wait_for(|| farm.run_file("agent-4.outcome.json").exists()).await;

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    assert_eq!(farm.host.calls("interrupt").len(), 2);
    farm.until_run_is("paused").await;
    assert_eq!(farm.latest_run().await["interrupted"], true);
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));

    let mut scenario = TriageFarm::held_scenario(json!({}));
    scenario["claude"]["result"] = found(json!([finding("Resumed")]))["result"].clone();
    farm.host.script(&scenario);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.inbox_of(1).await;
    let calls = farm.host.calls("claude");
    let sessions = |calls: &[Value], option| -> BTreeSet<String> {
        let values = calls.iter().map(|call| option_value(call, option).unwrap());
        values.map(String::from).collect()
    };
    let resumed = sessions(&calls[6..8], "--resume");
    assert_eq!(resumed.len(), 2);
    assert!(resumed.is_subset(&sessions(&calls[3..6], "--session-id")));
    let review = farm.latest_run().await["stages"][3].clone();
    assert_eq!(review["agents"], json!([4, 7, 8]));
    let judge = &farm.prompts_of("judge")[0];
    assert!(judge.contains("Kept goes wrong."), "{judge}");
    assert_eq!(judge.matches("Resumed goes wrong.").count(), 2, "{judge}");
}

#[tokio::test]
async fn a_stop_ends_every_reviewer() {
    let farm = TriageFarm::held(json!({"review": {"until": "/never"}})).await;
    farm.work_with_reviewers(3).await;
    farm.until_agents_started(6).await;

    assert_eq!(farm.command("stop", &json!({})).await.0, 200);

    assert_eq!(farm.host.calls("interrupt").len(), 3);
    farm.until_run_is("stopped").await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
}

#[tokio::test]
async fn a_reviewer_without_a_farmhand_takes_over_that_of_one_that_ended() {
    let others = claimed_with_items(json!({"until": "/never"}), 100..110);
    let farm = TriageFarm::start(&others).await;
    for number in 100..110 {
        assert_eq!(farm.plant_item(number).await.0, 200);
    }
    farm.until_agents_started(10).await;
    let [first, rest] = ["first", "rest"].map(|f| farm.fake_file(f));
    farm.host.script(&TriageFarm::held_scenario(json!({
        "review": {"until": rest},
        "review-1": {"until": first},
    })));

    farm.work_with_reviewers(3).await;

    let busy = async || {
        let busy = busy_farmhands(&farm.host).await;
        busy.as_array().unwrap().len()
    };
    farm.until_agents_started(15).await;
    assert_eq!(farm.prompts_of("review").len(), 2);
    assert_eq!(busy().await, 12);
    std::fs::write(&first, "").unwrap();
    farm.until_agents_started(16).await;
    assert_eq!(farm.prompts_of("review").len(), 3);
    assert_eq!(busy().await, 12);
    std::fs::write(&rest, "").unwrap();
    farm.inbox_of(1).await;
    assert_eq!(busy().await, 10);
}

#[tokio::test]
async fn a_judge_that_leaves_findings_out_or_unchecked_did_not_get_done() {
    for judged in [json!([scored("At 50", 50, "unchecked")]), json!([])] {
        let farm = TriageFarm::held(json!({
            "review": found(json!([finding("Real")])),
            "judge": found(judged),
        }))
        .await;
        farm.work_with_reviewers(1).await;

        let entry = farm.inbox_of(1).await.remove(0);

        assert_eq!(entry["title"], "Run paused: judge failed");
    }
}

#[tokio::test]
async fn a_resumed_agent_without_its_skill_pauses_and_retry_stage_starts_a_fresh_one() {
    let farm = TriageFarm::held(json!({"implement": {"until": "/never"}})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    let mut scenario = TriageFarm::held_scenario(json!({}));
    scenario["claude"]["replay"] = json!(farm.recording_with_skills(&[]));
    farm.host.script(&scenario);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    let entry = farm.inbox_of(1).await.remove(0);

    assert_eq!(
        (&entry["reason"], &entry["agent"]),
        (&"missing skill".into(), &3.into())
    );
    farm.until_run_is("paused").await;
    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    let agents = farm.host.calls("claude");
    assert!(option_value(&agents[2], "--resume").is_some());
    assert_eq!(option_value(&agents[3], "--resume"), None);
}

#[tokio::test]
async fn a_stopped_working_run_keeps_its_work_and_the_next_one_takes_it_up() {
    let farm = TriageFarm::start(&triage_scenario(
        facts(&["ready-for-agent"], &[]),
        &[CLAIM, UNREADY, RELEASE],
        working(json!({"implement": {"until": "/never"}})),
    ))
    .await;
    assert_eq!(farm.work().await.0, 200);
    wait_for(|| farm.host.calls("stdin").len() == 2).await;

    assert_eq!(farm.command("stop", &json!({})).await.0, 200);

    farm.until_run_is("stopped").await;
    assert_eq!(farm.host.tracker_writes(), [CLAIM, UNREADY, RELEASE]);
    assert_eq!(farm.worktrees(), 1);
    assert!(farm.has_branch(BRANCH));
    farm.host.script(&TriageFarm::held_scenario(json!({})));

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("finished").await;
    assert_eq!(farm.worktrees(), 1);
}

#[tokio::test]
async fn a_resumed_writer_reports_to_a_file_of_its_own() {
    let farm = TriageFarm::held(json!({"implement": {"until": "/never"}})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    let mut scenario = TriageFarm::held_scenario(json!({}));
    scenario["claude"]["outcome"] = json!({"status": "done", "summary": "Resumed and built."});
    farm.host.script(&scenario);

    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    let agents = farm.host.calls("claude");
    let session = option_value(&agents[1], "--session-id");
    assert_eq!(option_value(&agents[2], "--resume"), session);
    let prompts = farm.prompts();
    assert!(prompts[2].starts_with("Continue."), "{}", prompts[2]);
    assert!(prompts[2].contains("agent-3.report.json"));
    assert!(prompts[3].contains("Resumed and built."));
}

#[tokio::test]
async fn a_pause_that_comes_as_a_stage_gets_done_holds_the_next_one_back() {
    let farm = TriageFarm::held(json!({})).await;
    let pause = format!(
        "curl -s -m 0.4 -X POST -H 'content-type: application/json' -d '{{}}' {}/api/runs/1/pause || true",
        farm.host.base
    );
    farm.host.script(&TriageFarm::held_scenario(
        json!({"implement": {"run": pause}}),
    ));
    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("paused").await;

    let poll = farm.until("working", true).await;
    let run = &poll["runs"][TRIAGED.to_string()][0];
    assert_eq!(run["stages"], stage_list(3));
    assert_eq!(run["interrupted"], true);
    assert_eq!(farm.host.calls("claude").len(), 2);
    farm.inbox_of(0).await;
    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    let prompts = farm.prompts();
    assert_eq!(prompts.len(), STAGES.len());
    assert!(prompts[2].starts_with("/simplify "));
    assert!(prompts[2].contains("What implement found."));
}

#[tokio::test]
async fn a_pause_as_the_turn_ends_without_a_report_keeps_the_session() {
    let farm = TriageFarm::held(json!({})).await;
    let pause = format!(
        "curl -s -m 0.4 -X POST -H 'content-type: application/json' -d '{{}}' {}/api/runs/1/pause || true",
        farm.host.base
    );
    farm.host.script(&TriageFarm::held_scenario(
        json!({"implement": {"run": pause, "outcome": null}}),
    ));
    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("paused").await;

    let poll = farm.until("working", true).await;
    assert_eq!(poll["runs"][TRIAGED.to_string()][0]["interrupted"], true);
    farm.inbox_of(0).await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    wait_for(|| farm.host.calls("claude").len() == 3).await;
    let agents = farm.host.calls("claude");
    let session = option_value(&agents[1], "--session-id");
    assert_eq!(option_value(&agents[2], "--resume"), session);
}

/// A planted triage agent that holds its turn open until the returned file exists.
async fn holding(claude: Value) -> (TriageFarm, String) {
    let farm = TriageFarm::claimed(json!({})).await;
    let go_on = farm.fake_file("go-on");
    let mut scenario = json!({"until": go_on, "result": done()});
    let fields = scenario.as_object_mut().unwrap();
    fields.extend(claude.as_object().unwrap().clone());
    let seed = facts(&["needs-info"], &["kurokeita"]);
    farm.host.script(&triage_scenario(seed, &[], scenario));
    assert_eq!(farm.plant().await.0, 200);
    farm.until_agent_spoke(1).await;
    (farm, go_on)
}

#[tokio::test]
async fn feedback_during_a_turn_reaches_the_agent_and_the_one_result_ends_the_stage() {
    let (farm, go_on) = holding(json!({})).await;

    assert_eq!(farm.feedback(" ", false).await.0, 400);
    assert_eq!(farm.feedback("Use S3.", false).await.0, 200);

    farm.until_unread(&["Use S3."]).await;
    wait_for(|| farm.host.calls("feedback").len() == 1).await;
    let sent = &farm.host.calls("feedback")[0]["feedback"];
    assert_eq!(
        sent["message"],
        json!({"role": "user", "content": "Use S3."})
    );
    assert_eq!(sent["parent_tool_use_id"], Value::Null);
    assert_eq!(sent.get("priority"), None);
    std::fs::write(go_on, "").unwrap();
    farm.until_run_is("finished").await;
    farm.until_unread(&[]).await;
    assert_eq!(farm.dev_messages().await, ["Use S3."]);
}

#[tokio::test]
async fn feedback_after_the_last_tool_call_gets_a_turn_before_the_stage_ends() {
    let blocked = json!({"structured_output": {"status": "blocked", "summary": "No access."}});
    let nothing = json!({"structured_output": null});
    for (first, second) in [(blocked, done()), (done(), nothing)] {
        let (farm, go_on) = holding(json!({"result": first, "late": second})).await;
        assert_eq!(farm.feedback("You have access.", false).await.0, 200);
        wait_for(|| farm.host.calls("feedback").len() == 1).await;

        std::fs::write(go_on, "").unwrap();

        farm.until_run_is("finished").await;
        farm.until_unread(&[]).await;
        assert_eq!(farm.dev_messages().await, ["You have access."]);
    }
}

#[tokio::test]
async fn interrupt_now_is_read_at_once_and_the_work_it_put_aside_still_counts() {
    let (farm, go_on) = holding(json!({"result": still_running(), "background": done()})).await;

    assert_eq!(farm.feedback("Skip the docs.", true).await.0, 200);

    farm.until_unread(&[]).await;
    farm.until_run_is("running").await;
    let sent = &farm.host.calls("feedback")[0]["feedback"];
    assert_eq!(sent["priority"], "now");
    assert_eq!(sent["origin"], json!({"kind": "human"}));
    assert_eq!(sent["uuid"].as_str().unwrap().len(), 36);
    assert_eq!(farm.dev_messages().await, ["Skip the docs."]);
    std::fs::write(go_on, "").unwrap();
    farm.until_run_is("finished").await;
}

fn still_running() -> Value {
    json!({"structured_output": {"status": "blocked", "summary": "Still running."}})
}

impl TriageFarm {
    async fn until_turns_ended(&self, count: usize) {
        let log = self.run_file("agent-1.jsonl");
        let ended = |log: String| log.matches(r#""type":"result""#).count() == count;
        wait_for(|| std::fs::read_to_string(&log).is_ok_and(ended)).await;
    }

    fn crash_agent(&self) {
        let pid = self.host.calls("claude")[0]["pid"].to_string();
        let kill = Command::new("kill").args(["-9", &pid]).status();
        assert!(kill.unwrap().success());
    }
}

#[tokio::test]
async fn a_question_asked_once_an_interrupted_command_ends_gets_its_answer() {
    let input = json!({"questions": [question("Which?", false)]});
    let (farm, go_on) = holding(json!({
        "result": still_running(), "commands": ["build"], "server": true, "background": done(),
        "ask": request("late", "AskUserQuestion", &input),
    }))
    .await;
    assert_eq!(farm.feedback("Skip the docs.", true).await.0, 200);
    farm.until_unread(&[]).await;
    std::fs::write(go_on, "").unwrap();
    farm.until_turns_ended(1).await;

    std::fs::write(farm.fake_file("build"), "").unwrap();

    let entries = farm.inbox_of(1).await;
    assert_eq!(entries[0]["body"], "Which?");
    assert_eq!(farm.answer(&entries[0], &["One"]).await, 200);
    farm.until_run_is("finished").await;
    let answers = json!({"Which?": "One"});
    let responses = farm.control_responses();
    assert_eq!(responses, [allowed("late", &input, answers)]);
}

#[tokio::test]
async fn an_agent_that_leaves_a_process_running_still_ends_its_stage() {
    let (farm, go_on) = holding(json!({"server": true})).await;

    std::fs::write(go_on, "").unwrap();

    farm.until_run_is("finished").await;
}

#[tokio::test]
async fn the_stage_waits_for_every_interrupted_command_and_the_agent_reads_feedback_meanwhile() {
    let (farm, go_on) = holding(json!({
        "result": still_running(), "commands": ["build", "test"], "background": done(),
    }))
    .await;
    for text in ["Skip the docs.", "Skip the lint."] {
        assert_eq!(farm.feedback(text, true).await.0, 200);
        farm.until_unread(&[]).await;
    }
    std::fs::write(go_on, "").unwrap();
    farm.until_turns_ended(1).await;

    std::fs::write(farm.fake_file("build"), "").unwrap();
    farm.until_turns_ended(2).await;
    assert_eq!(farm.feedback("Be brief.", false).await.0, 200);
    farm.until_unread(&[]).await;
    farm.until_turns_ended(3).await;
    farm.until_run_is("running").await;
    std::fs::write(farm.fake_file("test"), "").unwrap();

    farm.until_run_is("finished").await;
    let read = ["Skip the docs.", "Skip the lint.", "Be brief."];
    assert_eq!(farm.dev_messages().await, read);
}

#[tokio::test]
async fn a_run_can_end_while_an_interrupted_command_never_does() {
    for (command, state) in [("pause", "paused"), ("stop", "stopped"), ("", "paused")] {
        let (farm, go_on) = holding(json!({"commands": ["server"]})).await;
        assert_eq!(farm.feedback("Skip the docs.", true).await.0, 200);
        farm.until_unread(&[]).await;
        std::fs::write(go_on, "").unwrap();
        farm.until_turns_ended(1).await;

        if command.is_empty() {
            farm.crash_agent();
        } else {
            assert_eq!(farm.command(command, &json!({})).await.0, 200);
        }

        farm.until_run_is(state).await;
        let asked_to_end = farm.host.calls("interrupt").len();
        assert_eq!(asked_to_end, usize::from(!command.is_empty()));
    }
}

#[tokio::test]
async fn a_turn_that_fails_while_an_interrupted_command_runs_pauses_the_run_at_once() {
    let limit = json!({"is_error": true, "result": "usage limit", "structured_output": null});
    let (farm, go_on) = holding(json!({"result": limit, "commands": ["build"]})).await;
    assert_eq!(farm.feedback("Skip the docs.", true).await.0, 200);
    farm.until_unread(&[]).await;

    std::fs::write(go_on, "").unwrap();

    farm.until_run_is("paused").await;
    let entries = farm.inbox_of(1).await;
    assert_eq!(entries[0]["title"], "Run paused: triage failed");
}

#[tokio::test]
async fn a_report_from_before_an_interrupted_command_ended_does_not_end_the_stage() {
    let farm = TriageFarm::held(json!({})).await;
    let go_on = farm.fake_file("go-on");
    farm.host.script(&TriageFarm::held_scenario(
        json!({"implement": {"until": go_on, "commands": ["build"]}}),
    ));
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    assert_eq!(farm.feedback("Skip the docs.", true).await.0, 200);
    farm.until_unread(&[]).await;
    std::fs::write(go_on, "").unwrap();
    wait_for(|| farm.run_file("agent-2.report.json").exists()).await;
    assert_eq!(farm.feedback("Be brief.", false).await.0, 200);
    farm.until_unread(&[]).await;
    assert_eq!(farm.host.calls("claude").len(), 2);

    let report = json!({"status": "done", "summary": "Built after all."});
    std::fs::write(farm.run_file("agent-2.report.json"), report.to_string()).unwrap();
    std::fs::write(farm.fake_file("build"), "").unwrap();

    farm.until_run_is("finished").await;
    assert!(farm.prompts()[2].contains("Built after all."));
}

#[tokio::test]
async fn feedback_waits_for_the_answer_to_an_open_question_and_interrupt_now_closes_it() {
    let input = json!({"questions": [question("Which?", false)]});
    let ask = request("ask", "AskUserQuestion", &input);
    let farm = TriageFarm::asked(std::slice::from_ref(&ask)).await;
    let entries = farm.inbox_of(1).await;
    assert_eq!(farm.feedback("Be brief.", false).await.0, 200);
    farm.until_unread(&["Be brief."]).await;
    assert_eq!(farm.answer(&entries[0], &["One"]).await, 200);
    farm.until_run_is("finished").await;
    farm.until_unread(&[]).await;

    let farm = TriageFarm::asked(&[ask]).await;
    let entries = farm.inbox_of(1).await;
    assert_eq!(farm.feedback("Skip it.", true).await.0, 200);
    farm.inbox_of(0).await;
    assert_eq!(farm.answer(&entries[0], &["One"]).await, 404);
    farm.until_run_is("finished").await;
    assert_eq!(farm.dev_messages().await, ["Skip it."]);
}

#[tokio::test]
async fn feedback_that_no_agent_read_goes_into_the_next_prompt_once() {
    let farm = TriageFarm::claimed(json!({})).await;
    let scenario = |claude| triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    farm.host.script(&scenario(silent(&farm)));
    farm.plant().await;
    wait_for(|| farm.host.calls("stdin").len() == 1).await;
    assert_eq!(farm.feedback("Use S3.", false).await.0, 200);
    farm.until_unread(&["Use S3."]).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    assert_eq!(farm.feedback("Be brief.", true).await.0, 200);
    farm.until_unread(&["Use S3.", "Be brief."]).await;

    farm.host.script(&scenario(json!({"until": "/never"})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_agent_spoke(2).await;
    farm.until_unread(&[]).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    assert_eq!(farm.feedback("Go on.", false).await.0, 200);
    farm.host.script(&scenario(json!({"result": done()})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;

    let prompts = farm.prompts();
    let (command, rest) = prompts[1].split_once("\n\n").unwrap();
    assert!(command.starts_with("/mattpocock-skills:triage "));
    let queued =
        "The dev's feedback, sent before you began:\n\nUse S3.\n\nBe brief.\n\nYou are the triage";
    assert!(rest.starts_with(queued), "{rest}");
    let queued = "The dev's feedback, sent before you began:\n\nGo on.\n\nContinue.";
    assert!(prompts[2].starts_with(queued), "{}", prompts[2]);
    assert!(farm.host.calls("feedback").len() <= 1, "none went twice");
}

#[tokio::test]
async fn an_outcome_from_before_the_feedback_does_not_end_the_run_when_its_turn_is_cut_off() {
    for crash in [false, true] {
        let (farm, go_on) = holding(json!({"late": null})).await;
        assert_eq!(farm.feedback("Use the other tag.", false).await.0, 200);
        wait_for(|| farm.host.calls("feedback").len() == 1).await;
        std::fs::write(go_on, "").unwrap();
        farm.until_unread(&[]).await;

        if crash {
            farm.crash_agent();
        } else {
            assert_eq!(farm.command("pause", &json!({})).await.0, 200);
        }

        farm.until_run_is("paused").await;
    }
}

#[tokio::test]
async fn a_pause_leaves_feedback_the_agent_has_not_read_for_the_next_prompt() {
    let (farm, _) = holding(json!({})).await;
    assert_eq!(farm.feedback("Use S3.", false).await.0, 200);
    wait_for(|| farm.host.calls("feedback").len() == 1).await;

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    farm.until_run_is("paused").await;
    farm.until_unread(&["Use S3."]).await;
}

#[tokio::test]
async fn an_error_of_the_cli_itself_does_not_use_up_queued_feedback() {
    let farm = TriageFarm::claimed(json!({})).await;
    let scenario = |claude| triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], claude);
    farm.host.script(&scenario(silent(&farm)));
    farm.plant().await;
    wait_for(|| farm.host.calls("stdin").len() == 1).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_run_is("paused").await;
    assert_eq!(farm.feedback("Use S3.", false).await.0, 200);

    let error = json!({"type": "assistant", "message": {"model": "<synthetic>",
        "role": "assistant", "content": [{"type": "text", "text": "API Error: 529"}]}});
    let replay = farm.fake_file("api-error");
    std::fs::write(&replay, format!("{error}\n{{\"type\":\"result\"}}")).unwrap();
    let failed = json!({"subtype": "success", "is_error": true, "result": "API Error: 529"});
    farm.host
        .script(&scenario(json!({"replay": replay, "result": failed})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("paused").await;
    assert_eq!(farm.inbox_of(1).await[0]["reason"], "failed");
    farm.until_unread(&["Use S3."]).await;
}

#[tokio::test]
async fn an_ended_run_refuses_feedback() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    farm.plant().await;
    farm.until_agent_spoke(1).await;
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    let (status, body) = farm.feedback("Too late.", false).await;
    assert_eq!(status, 409);
    let error = "This run has ended, so no agent will read the feedback";
    assert_eq!(body["error"], error);
    farm.until_unread(&[]).await;
}

#[tokio::test]
async fn a_working_run_with_tracker_writes_off_gets_done_without_a_pull_request() {
    let decided = json!({"status": "done", "summary": "Would open it."});
    let farm = TriageFarm::held(json!({"draft-pr": {"outcome": decided}})).await;
    std::fs::write(farm.fake_file(".env"), "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("finished").await;
    for agent in farm.host.calls("claude") {
        let args = agent["claude"].as_array().unwrap();
        for denied in ["Bash(git push *)", "Bash(gh pr create *)"] {
            assert!(args.contains(&json!(denied)), "{denied}");
        }
    }
}

#[tokio::test]
async fn project_settings_are_checked_and_survive_a_restart() {
    let farm = TriageFarm::held(json!({})).await;
    let saved = projects(&farm.host).await[0].clone();
    assert_eq!(saved["qualityGateCommands"], json!([]));
    assert_eq!(saved["branchNameTemplate"], "{kind}/{id}-{slug}");
    assert_eq!(saved["environmentVariables"], json!([]));
    assert_eq!(saved["instructionFiles"], json!([]));
    assert_eq!(saved["browserSkill"], Value::Null);

    for refused in [
        json!({"browserSkill": "sign in"}),
        json!({"branchNameTemplate": "{kind}/{number}"}),
        json!({"branchNameTemplate": "{kind}..{id}"}),
        json!({"environmentVariables": [{"name": " ", "value": "x"}]}),
        json!({"environmentVariables": [{"name": "A=B", "value": "x"}]}),
        json!({"instructionFiles": ["/etc/hosts"]}),
        json!({"instructionFiles": ["docs/../../secrets.md"]}),
    ] {
        let (status, body) = farm.save_settings(refused.clone()).await;
        assert_eq!(status, 400, "{refused}: {body}");
    }
    assert_eq!(projects(&farm.host).await[0], saved);

    let blank = farm.save_settings(json!({"browserSkill": " / "})).await;
    assert_eq!(blank.1["project"]["browserSkill"], Value::Null);
    let settings = json!({
        "browserSkill": " /team:sign-in ",
        "qualityGateCommands": [" pnpm lint ", "", "cargo test"],
        "branchNameTemplate": " {user}/{id} ",
        "environmentVariables": [{"name": " KEY ", "value": " as is "}],
        "instructionFiles": [" docs/style.md ", "", "AGENTS.md", "docs/style.md"],
    });
    assert_eq!(farm.save_settings(settings).await.0, 200);
    drop(farm.host);
    let restarted = Host::start(farm.data.path());
    let saved = projects(&restarted).await[0].clone();
    assert_eq!(saved["browserSkill"], "team:sign-in");
    assert_eq!(
        saved["qualityGateCommands"],
        json!(["pnpm lint", "cargo test"])
    );
    assert_eq!(saved["branchNameTemplate"], "{user}/{id}");
    assert_eq!(
        saved["environmentVariables"],
        json!([{"name": "KEY", "value": " as is "}])
    );
    assert_eq!(
        saved["instructionFiles"],
        json!(["docs/style.md", "AGENTS.md"])
    );
}

#[tokio::test]
async fn working_directories_are_folders_of_the_clone_with_one_default() {
    let farm = TriageFarm::held(json!({})).await;
    let farm = farm.in_a_monorepo(json!({})).await;
    let elsewhere = tempfile::tempdir().unwrap();
    let link = farm.clone.path().join("elsewhere");
    std::os::unix::fs::symlink(elsewhere.path(), link).unwrap();
    let saved = projects(&farm.host).await[0].clone();
    assert_eq!(saved["defaultWorkingDirectory"], ".", "the first one");

    for refused in [
        json!(["../"]),
        json!(["apps/../.."]),
        json!([elsewhere.path()]),
        json!(["elsewhere"]),
        json!(["apps/none"]),
        json!([SETUP_SCRIPT]),
        json!([".git"]),
        json!([".git/hooks"]),
        json!(["apps/web", "apps/web"]),
        json!(["apps/web", "apps/web/"]),
    ] {
        let list = json!({"workingDirectories": refused});
        let (status, body) = farm.save_settings(list).await;
        assert_eq!(status, 400, "{refused}: {body}");
    }
    assert_eq!(projects(&farm.host).await[0], saved);

    let both = json!(["apps/web", "apps/api"]);
    for (list, chosen, default) in [
        (&both, json!("apps/api"), json!("apps/api")),
        (&both, json!("."), json!("apps/web")),
        (&json!([]), json!("apps/api"), Value::Null),
    ] {
        let settings = json!({"workingDirectories": list, "defaultWorkingDirectory": chosen});
        assert_eq!(farm.save_settings(settings).await.0, 200);
        let saved = projects(&farm.host).await[0].clone();
        assert_eq!(&saved["workingDirectories"], list);
        assert_eq!(saved["defaultWorkingDirectory"], default);
    }
}

const THIS_REPO: &str = "kurokeita/agents_farm";

/// Work item 41 as `facts` says, with these `gh` calls that succeed. Any other write fails.
fn move_scenario(facts: Value, allowed: &[&str]) -> Value {
    let mut scenario = triage_scenario(facts, &[], json!({"until": "/never"}));
    let gh = scenario["gh"].as_array_mut().unwrap();
    gh.extend(allowed.iter().map(|call| {
        let args: Vec<_> = call.split(' ').collect();
        json!({ "args": args })
    }));
    scenario
}

fn label(name: &str) -> String {
    format!("api repos/{THIS_REPO}/labels/{name}")
}

fn edit(change: &str) -> String {
    format!("issue edit {TRIAGED} --repo {THIS_REPO} {change}")
}

const IN_ANOTHER_REPO: &str = "https://github.com/acme/widgets/pull/3";

/// Open pull requests, each with whether it is a draft, on a work item of the dev's.
fn linked(pull_requests: &[(bool, &str)]) -> Value {
    let nodes: Vec<_> = pull_requests
        .iter()
        .map(
            |(draft, url)| json!({"isDraft": draft, "state": "OPEN", "url": url, "headRefOid": ""}),
        )
        .collect();
    let mut facts = facts(&[], &["kurokeita"]);
    facts["closedByPullRequestsReferences"] = json!({ "nodes": nodes });
    facts
}

impl TriageFarm {
    async fn move_to(&self, action: &str) -> (u16, Value) {
        let path = format!("/api/projects/1/work-items/{TRIAGED}/move");
        let body = json!({ "action": action });
        send(reqwest::Method::POST, &self.host, &path, &body).await
    }

    /// Every `gh` write in full, the failed ones too.
    fn gh_writes(&self) -> Vec<String> {
        let words = |call: &Value| -> Vec<String> { serde_json::from_value(call.clone()).unwrap() };
        let calls = self.host.calls("gh");
        calls.iter().map(|c| words(&c["gh"]).join(" ")).collect()
    }
}

#[tokio::test]
async fn a_triage_tag_move_leaves_one_tag_and_starts_no_run() {
    let create = format!("label create ready-for-agent --repo {THIS_REPO}");
    let add = |tag: &str| edit(&format!("--add-label {tag}"));
    let remove = |tags: &str| edit(&format!("--remove-label {tags}"));
    for (tags, action, labels, writes) in [
        (
            vec!["needs-info", "bug", "needs-triage"],
            "ready-for-agent",
            vec![label("ready-for-agent")],
            vec![add("ready-for-agent"), remove("needs-triage,needs-info")],
        ),
        (
            vec![],
            "ready-for-agent",
            vec![],
            vec![create, add("ready-for-agent")],
        ),
        (
            vec!["ready-for-agent"],
            "ready-for-human",
            vec![label("ready-for-human")],
            vec![add("ready-for-human"), remove("ready-for-agent")],
        ),
        (
            vec!["ready-for-human", "ready-for-agent"],
            "ready-for-agent",
            vec![],
            vec![remove("ready-for-human")],
        ),
        (
            vec!["ready-for-human", "needs-info"],
            "new",
            vec![],
            vec![remove("ready-for-human")],
        ),
    ] {
        let allowed: Vec<&str> = labels.iter().chain(&writes).map(|c| c.as_str()).collect();
        let farm = TriageFarm::start(&move_scenario(facts(&tags, &[]), &allowed)).await;

        let (status, body) = farm.move_to(action).await;

        assert_eq!(status, 200, "{tags:?} to {action}: {body}");
        assert_eq!(farm.gh_writes(), writes);
        assert!(farm.host.calls("claude").is_empty());
        assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    }
}

#[tokio::test]
async fn publish_and_unpublish_write_each_pull_request_in_its_own_repository() {
    let published = "https://github.com/kurokeita/agents_farm/pull/8";
    for (pull_requests, action, writes) in [
        (
            [
                (true, PULL_REQUEST),
                (false, published),
                (true, IN_ANOTHER_REPO),
            ],
            "publish",
            vec![
                format!("pr ready {PULL_REQUEST}"),
                format!("pr ready {IN_ANOTHER_REPO}"),
            ],
        ),
        (
            [
                (false, PULL_REQUEST),
                (false, published),
                (false, IN_ANOTHER_REPO),
            ],
            "unpublish",
            vec![
                format!("pr ready {PULL_REQUEST} --undo"),
                format!("pr ready {published} --undo"),
                format!("pr ready {IN_ANOTHER_REPO} --undo"),
            ],
        ),
    ] {
        let allowed: Vec<&str> = writes.iter().map(|w| w.as_str()).collect();
        let farm = TriageFarm::start(&move_scenario(linked(&pull_requests), &allowed)).await;

        let (status, body) = farm.move_to(action).await;

        assert_eq!(status, 200, "{action}: {body}");
        assert_eq!(farm.gh_writes(), writes);
    }
}

#[tokio::test]
async fn send_back_unassigns_only_the_dev() {
    let release = edit(RELEASE);
    let held = move_scenario(facts(&[], &["kurokeita"]), &[&release]);
    let farm = TriageFarm::start(&held).await;
    for (sent_back, item) in [
        (1, facts(&[], &["kurokeita"])),
        (2, facts(&["needs-info"], &["kurokeita"])),
        (3, facts(&[], &["kurokeita", "octocat"])),
    ] {
        farm.host.script(&move_scenario(item, &[&release]));
        let (status, body) = farm.move_to("send-back").await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(farm.gh_writes(), vec![release.clone(); sent_back]);
    }
}

#[tokio::test]
async fn a_moved_item_is_pending_in_its_target_state_and_then_settles_with_no_poll() {
    let release = edit(RELEASE);
    let with_no_polls = |facts| {
        let mut scenario = move_scenario(facts, &[&release]);
        scenario["gh"][0]["exit"] = 1.into();
        scenario
    };
    let held = facts(&[], &["kurokeita"]);
    let farm = TriageFarm::start(&move_scenario(held.clone(), &[])).await;
    farm.host.script(&with_no_polls(held));
    poll_until(&farm.host, |p| p["status"] == "failed").await;
    let mut stream = EventStream::open(&farm.host).await;

    let while_it_moves = async {
        let first_pending = stream.find(|_, data| {
            let snapshot: Value = serde_json::from_str(data).ok()?;
            let poll = snapshot["farm"]["polls"].as_object()?.values().next()?;
            item(poll, TRIAGED)
                .filter(|w| w["pending"] == true)
                .cloned()
        });
        let before_its_target_is_known = &first_pending.await["state"];
        assert_eq!(before_its_target_is_known, "working");
        wait_for(|| !farm.gh_writes().is_empty()).await;
        let pending = poll_until(&farm.host, |_| true).await;
        let shown = item(&pending, TRIAGED).unwrap();
        assert_eq!(
            (&shown["state"], &shown["pending"]),
            (&"new".into(), &true.into())
        );
        assert_eq!(pending["plots"], json!([TRIAGED]), "it may have to return");
        for (status, body) in [farm.plant().await, farm.move_to("send-back").await] {
            assert_eq!(status, 409, "{body}");
            assert!(body["error"].as_str().unwrap().contains("being moved"));
        }
        farm.host.script(&with_no_polls(facts(&[], &[])));
    };
    let ((status, body), ()) = tokio::join!(farm.move_to("send-back"), while_it_moves);

    assert_eq!(status, 200, "{body}");
    let poll = farm.until("new", false).await;
    assert_eq!(poll["plots"], json!([null]));
    assert_eq!(poll["status"], "failed", "no poll brought it");
}

#[tokio::test]
async fn a_failure_after_the_first_pull_request_keeps_what_changed_and_shows_the_error() {
    let first = format!("pr ready {PULL_REQUEST}");
    let drafts = linked(&[(true, PULL_REQUEST), (true, IN_ANOTHER_REPO)]);
    let farm = TriageFarm::start(&move_scenario(drafts, &[&first])).await;

    let (status, body) = farm.move_to("publish").await;

    assert_eq!(status, 502);
    assert!(body["error"].as_str().unwrap().contains("unscripted call"));
    let second = format!("pr ready {IN_ANOTHER_REPO}");
    assert_eq!(farm.gh_writes(), [first, second]);
    let poll = farm.until("drafted", false).await;
    assert_eq!(poll["plots"], json!([TRIAGED]));
}

#[tokio::test]
async fn a_tag_that_cannot_replace_the_old_one_is_taken_off_again() {
    let label = label("ready-for-agent");
    let (add, undo) = (
        edit("--add-label ready-for-agent"),
        edit("--remove-label ready-for-agent"),
    );
    let seed = facts(&["needs-info"], &[]);
    let farm = TriageFarm::start(&move_scenario(seed, &[&label, &add, &undo])).await;

    let (status, _) = farm.move_to("ready-for-agent").await;

    assert_eq!(status, 502);
    let failed = edit("--remove-label needs-info");
    assert_eq!(farm.gh_writes(), [add, failed, undo]);
    farm.until("needs-info", false).await;
}

#[tokio::test]
async fn a_move_that_never_answers_fails_and_the_work_item_can_be_moved_again() {
    let (label, add) = (
        label("ready-for-agent"),
        edit("--add-label ready-for-agent"),
    );
    let scenario = move_scenario(facts(&[], &[]), &[&label, &add]);
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with_env(data.path(), scenario.clone(), &[TRACKER_TIMEOUT]);
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;
    let mut hanging = scenario.clone();
    let last = hanging["gh"].as_array_mut().unwrap().last_mut().unwrap();
    last["until"] = json!(host.fakes.path().join("never"));
    host.script(&hanging);
    let path = format!("/api/projects/1/work-items/{TRIAGED}/move");
    let body = json!({"action": "ready-for-agent"});
    let move_it = || send(reqwest::Method::POST, &host, &path, &body);

    assert_eq!(move_it().await, (502, json!({ "error": TIMED_OUT })));

    let poll = poll_until(&host, |_| true).await;
    let shown = item(&poll, TRIAGED).unwrap();
    assert_eq!(
        (&shown["state"], &shown["pending"]),
        (&"new".into(), &false.into())
    );
    host.script(&scenario);
    assert_eq!(move_it().await, (200, json!({})));
}

const MOVES: [&str; 6] = [
    "ready-for-agent",
    "ready-for-human",
    "new",
    "publish",
    "unpublish",
    "send-back",
];

#[tokio::test]
async fn the_host_refuses_a_move_that_does_not_apply() {
    let of_another = |mut facts: Value| {
        facts["assignees"] = json!({"nodes": [{"login": "octocat"}]});
        facts
    };
    let draft = || linked(&[(true, PULL_REQUEST)]);
    let published = || linked(&[(false, PULL_REQUEST)]);
    let scenario = |facts| move_scenario(facts, &[]);
    let farm = TriageFarm::start(&scenario(facts(&[], &[]))).await;
    for (item, refused) in [
        (of_another(facts(&["needs-info"], &[])), &MOVES[..]),
        (of_another(facts(&["ready-for-agent"], &[])), &MOVES),
        (of_another(facts(&[], &[])), &MOVES),
        (of_another(draft()), &MOVES),
        (of_another(published()), &MOVES),
        (json!({"state": "CLOSED"}), &MOVES),
        (facts(&["wontfix"], &["kurokeita"]), &MOVES),
        (facts(&[], &[]), &MOVES[2..]),
        (facts(&["needs-info"], &[]), &MOVES[2..]),
        (facts(&["ready-for-human"], &["kurokeita"]), &MOVES[3..]),
        (facts(&[], &["kurokeita"]), &MOVES[..5]),
        (
            draft(),
            &["ready-for-agent", "new", "unpublish", "send-back"],
        ),
        (published(), &["ready-for-human", "publish", "send-back"]),
    ] {
        farm.host.script(&scenario(item.clone()));
        for action in refused {
            let (status, body) = farm.move_to(action).await;
            assert_eq!(status, 409, "{action} of {item}: {body}");
        }
    }
    assert_eq!(farm.gh_writes(), [""; 0]);
}

#[tokio::test]
async fn an_unfinished_run_refuses_every_move() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    assert_eq!(farm.plant().await.0, 200);
    for state in ["running", "paused"] {
        farm.until_run_is(state).await;
        for action in MOVES {
            let (status, body) = farm.move_to(action).await;
            assert_eq!(status, 409, "{action} while {state}");
            assert!(body["error"].as_str().unwrap().contains("unfinished run"));
        }
        if state == "running" {
            wait_for(|| !farm.host.calls("stdin").is_empty()).await;
            assert_eq!(farm.command("pause", &json!({})).await.0, 200);
        }
    }
    assert_eq!(farm.gh_writes(), [""; 0]);
}

#[tokio::test]
async fn no_move_writes_while_tracker_writes_are_off() {
    let farm = TriageFarm::start(&move_scenario(facts(&[], &["kurokeita"]), &[])).await;
    let env_file = farm.host.fakes.path().join(".env");
    std::fs::write(env_file, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();

    let (status, body) = farm.move_to("send-back").await;

    assert_eq!(status, 409);
    assert_eq!(body["error"], "Tracker writes are off");
    assert_eq!(farm.gh_writes(), [""; 0]);
    farm.until("working", false).await;
}

// Recorded from the scratch project with read calls. Names, ids and addresses are replaced.
const RECORDED_AZURE: &str = include_str!("../fakes/fixtures/azure-poll.json");
const AZURE_URL: &str = "https://dev.azure.com/acme/agents-farm";
const AZURE_ORIGIN: &str = "https://dev:s3cret@dev.azure.com/acme/agents-farm/_git/agents-farm";
const IN_AREA: &str = "[System.AreaPath] UNDER 'agents-farm\\Greenhouse'";
const IN_SPRINT: &str = "[System.AreaPath] UNDER 'agents-farm\\Greenhouse' \
    AND [System.IterationPath] = @CurrentIteration";
/// Those that the recorded poll puts on plots.
const PLANTED: &str = " OR [System.Id] IN (2, 10, 13)";

fn az_call(args: &[&str], stdin: Value, stdout: &Value) -> Value {
    let mut args = args.to_vec();
    if !stdin.is_null() {
        args.extend(["--http-method", "POST", "--in-file", "/dev/stdin"]);
    }
    let organization = "https://dev.azure.com/acme";
    args.extend(["--org", organization, "--detect", "false", "-o", "json"]);
    json!({"args": args, "stdin": stdin, "stdout": stdout.to_string()})
}

fn az_invoke(resource: &str, options: &[&str], stdin: Value, stdout: &Value) -> Value {
    let mut args = vec!["devops", "invoke", "--area", "wit", "--resource", resource];
    args.extend(["--api-version", "7.1", "--route-parameters"]);
    args.push("project=agents-farm");
    args.extend(options);
    az_call(&args, stdin, stdout)
}

fn wiql(more: &str, after: i64, top: usize, found: &[i64]) -> Value {
    let query = format!(
        "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND {more} \
         AND [System.Id] > {after} ORDER BY [System.Id]"
    );
    let found: Vec<Value> = found.iter().map(|id| json!({"id": id})).collect();
    let top = format!("$top={top}");
    let options = ["--query-parameters", &top];
    let found = json!({"workItems": found});
    az_invoke("wiql", &options, json!({"query": query}), &found)
}

fn ids(list: &Value) -> Vec<i64> {
    let list = list.as_array().unwrap();
    list.iter().map(|w| w["id"].as_i64().unwrap()).collect()
}

/// Answers for the auth check, and for a poll of each of `scopes`.
fn azure_scenario(recorded: &Value, scopes: &[&str]) -> Value {
    let items = &recorded["items"];
    let (all, mine) = (ids(&items["value"]), ids(&recorded["mine"]["workItems"]));
    let batch = json!({"ids": all, "$expand": "relations", "errorPolicy": "omit"});
    let list = ["repos", "pr", "list", "--project"];
    let project = ["00000000-0000-0000-0000-000000000001"];
    let active = ["--status", "active", "--top", "100", "--skip", "0"];
    let repo = ["--project", "agents-farm", "--repository", "agents-farm"];
    let mut calls = vec![
        az_invoke("workItemTypes", &[], Value::Null, &recorded["kinds"]),
        az_invoke("workItemsBatch", &[], batch, items),
        az_call(
            &[&list[..], &project, &active].concat(),
            Value::Null,
            &recorded["prs"],
        ),
        az_call(
            &[&["repos", "show"], &repo[..]].concat(),
            Value::Null,
            &json!({}),
        ),
    ];
    for scope in scopes {
        let of_me = format!("({scope}) AND [System.AssignedTo] = @Me");
        calls.push(wiql(&format!("({scope})"), 0, 1, &all[..all.len().min(1)]));
        calls.push(wiql(&format!("({scope})"), 0, 5_000, &all));
        calls.push(wiql(&of_me, 0, 5_000, &mine));
    }
    json!({"az": calls})
}

fn azure_body(clone: &Path, changes: &Value) -> Value {
    let mut body = project_body(clone, AZURE_URL);
    body["tracker"] = "azure_devops".into();
    body["areaPath"] = "agents-farm\\Greenhouse".into();
    let changes = changes.as_object().unwrap().clone();
    body.as_object_mut().unwrap().extend(changes);
    body
}

/// The recorded poll with some fields of one work item replaced.
fn azure_with(number: i64, changes: Value) -> Value {
    let mut recorded = recorded_azure();
    let items = recorded["items"]["value"].as_array_mut().unwrap();
    let item = items.iter_mut().find(|w| w["id"] == number).unwrap();
    let changes = changes.as_object().unwrap().clone();
    item["fields"].as_object_mut().unwrap().extend(changes);
    recorded
}

struct AzureFarm {
    host: Host,
    clone: tempfile::TempDir,
    data: tempfile::TempDir,
}

impl AzureFarm {
    async fn start(scenario: Value, poll_interval_ms: u64) -> AzureFarm {
        let data = tempfile::tempdir().unwrap();
        let clone = clone_with_origin(Some(AZURE_ORIGIN));
        let host = Host::start_polling(data.path(), scenario, poll_interval_ms);
        let farm = AzureFarm { host, clone, data };
        let (status, body) = farm.save(reqwest::Method::POST, "", json!({})).await;
        assert_eq!(status, 200, "{body}");
        farm
    }

    async fn save(&self, method: reqwest::Method, id: &str, changes: Value) -> (u16, Value) {
        let body = azure_body(self.clone.path(), &changes);
        send(method, &self.host, &format!("/api/projects{id}"), &body).await
    }
}

fn recorded_azure() -> Value {
    serde_json::from_str(RECORDED_AZURE).unwrap()
}

#[tokio::test]
async fn an_azure_devops_project_passes_auth_and_survives_a_restart() {
    let farm = AzureFarm::start(azure_scenario(&recorded_azure(), &[IN_SPRINT]), 100).await;

    let edit = json!({"trackerUrl": format!("{AZURE_URL}/_boards"), "areaPath": " \\agents-farm\\Greenhouse\\ "});
    let (status, body) = farm.save(reqwest::Method::PUT, "/1", edit).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["warning"], Value::Null);
    let saved = &body["project"];
    assert_eq!(saved["trackerUrl"], AZURE_URL);
    assert_eq!(saved["areaPath"], "agents-farm\\Greenhouse");
    assert_eq!(saved["iteration"], "current");
    assert_eq!(saved["repoUrl"], format!("{AZURE_URL}/_git/agents-farm"));
    drop(farm.host);
    let file = std::fs::read(farm.data.path().join("agents_farm.sqlite")).unwrap();
    assert!(!file.windows(6).any(|bytes| bytes == b"s3cret"));
    let restarted = Host::start(farm.data.path());
    assert_eq!(projects(&restarted).await, json!([saved]));
}

#[tokio::test]
async fn an_azure_devops_project_is_refused_without_its_area_its_iteration_or_its_host() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start(data.path());
    let clone = clone_with_origin(Some(AZURE_ORIGIN));
    let on_github = clone_with_origin(Some("https://github.com/acme/widgets.git"));
    let path = on_github.path().to_str().unwrap();
    for (change, shown) in [
        (json!({"areaPath": " "}), "Area path"),
        (json!({"iteration": {"under": ""}}), "Iteration path"),
        (
            json!({"trackerUrl": "https://github.com/acme/widgets"}),
            "dev.azure.com",
        ),
        (json!({"clonePath": path}), "not a repo on Azure DevOps"),
        (
            json!({"tracker": "github", "trackerUrl": "https://github.com/acme/widgets"}),
            "on Azure DevOps",
        ),
    ] {
        let body = azure_body(clone.path(), &change);
        let (status, answer) = send(reqwest::Method::POST, &host, "/api/projects", &body).await;
        assert_eq!(status, 400, "{change}: {answer}");
        assert!(
            answer["error"].as_str().unwrap().contains(shown),
            "{answer}"
        );
    }
    assert_eq!(projects(&host).await, json!([]));
}

#[tokio::test]
async fn a_failed_azure_devops_auth_check_names_the_part_that_failed() {
    let mut scenario = azure_scenario(&recorded_azure(), &[IN_SPRINT]);
    scenario["az"][3]["exit"] = 1.into();
    scenario["az"][3]["stderr"] = "TF401019: no such repo".into();
    scenario["az"][4]["exit"] = 1.into();
    scenario["az"][4]["stderr"] = "TF51011: no such area path".into();
    let farm = AzureFarm::start(scenario, 100).await;

    let (status, body) = farm.save(reqwest::Method::PUT, "/1", json!({})).await;

    assert_eq!(status, 200, "{body}");
    let warning = body["warning"].as_str().unwrap();
    assert!(
        warning.contains("scope: TF51011") && warning.contains("repo agents-farm: TF401019"),
        "{warning}"
    );
}

#[tokio::test]
async fn two_projects_share_an_azure_devops_project_only_with_areas_apart() {
    let farm = AzureFarm::start(azure_scenario(&recorded_azure(), &[IN_SPRINT]), 100).await;
    let with_area = async |area: &str| {
        let area = json!({"areaPath": area, "iteration": "any"});
        farm.save(reqwest::Method::POST, "", area).await
    };

    for taken in ["agents-farm", "agents-farm\\greenhouse\\Bench"] {
        let (status, body) = with_area(taken).await;
        assert_eq!(status, 409, "{body}");
    }
    let (status, body) = with_area("agents-farm\\Barn").await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn an_azure_devops_poll_derives_work_items_and_follows_changes_between_polls() {
    let planted = format!("{IN_SPRINT}{PLANTED}");
    let scopes = [IN_SPRINT, &planted];
    let farm = AzureFarm::start(azure_scenario(&recorded_azure(), &scopes), 100).await;

    let poll = poll_until(&farm.host, |p| p["workItems"].is_array()).await;

    assert_eq!(poll["status"], "ok");
    let states: Vec<_> = poll["workItems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| (w["number"].as_i64().unwrap(), w["state"].as_str().unwrap()))
        .collect();
    let expected = [
        (1, "ready-for-agent"),
        (2, "drafted"),
        (3, "needs-info"),
        (5, "done"),
        (8, "ready-for-agent"),
        (9, "new"),
        (10, "ready-for-merge"),
        (13, "working"),
        (14, "done"),
        (15, "new"),
    ];
    assert_eq!(states, expected);
    assert_eq!(poll["plots"], json!([2, 10, 13]));
    let drafted = item(&poll, 2).unwrap();
    assert_eq!(drafted["owner"], "mine");
    assert_eq!(drafted["kind"], "Product Backlog Item");
    assert_eq!(drafted["labels"], json!(["sensors"]));
    assert_eq!(drafted["assignees"], json!(["Dev One"]));
    assert_eq!(drafted["url"], format!("{AZURE_URL}/_workitems/edit/2"));
    assert_eq!(drafted["bodyFormat"], "markdown");
    let body = drafted["body"].as_str().unwrap();
    assert!(body.contains(r#"{ "celsius": 21.5 }"#), "{body}");
    assert_eq!(item(&poll, 1).unwrap()["owner"], "unassigned");
    assert_eq!(item(&poll, 1).unwrap()["body"], "");
    let bug = item(&poll, 10).unwrap()["body"].as_str().unwrap();
    assert!(bug.contains("Set the unit to Fahrenheit"), "{bug}");

    let changed = azure_with(3, json!({"System.State": "Done"}));
    farm.host.script(&azure_scenario(&changed, &scopes));
    poll_until(&farm.host, |p| item(p, 3).unwrap()["state"] == "done").await;
}

#[tokio::test]
async fn a_planted_azure_devops_work_item_stays_when_its_sprint_ends() {
    let planted = format!("{IN_SPRINT}{PLANTED}");
    let scenario = azure_scenario(&recorded_azure(), &[IN_SPRINT, &planted]);
    let farm = AzureFarm::start(scenario, 100).await;
    poll_until(&farm.host, |p| p["plots"] == json!([2, 10, 13])).await;

    let mut left = azure_with(13, json!({"System.State": "Done"}));
    let items = left["items"]["value"].as_array_mut().unwrap();
    items.retain(|w| [2, 10, 13].contains(&w["id"].as_i64().unwrap()));
    farm.host.script(&azure_scenario(&left, &[&planted]));

    // Only the query that names the planted ones is scripted, so their ids were in it.
    let poll = poll_until(&farm.host, |p| p["plots"] == json!([2, 10])).await;
    assert_eq!(poll["workItems"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn a_new_iteration_is_polled_at_once_and_keeps_the_plots_but_a_new_area_does_not() {
    let any = format!("{IN_AREA}{PLANTED}");
    let scenario = azure_scenario(&recorded_azure(), &[IN_SPRINT, &any]);
    let farm = AzureFarm::start(scenario, 60_000).await;
    poll_until(&farm.host, |p| p["status"] == "ok").await;

    let edit = json!({"iteration": "any"});
    let (status, body) = farm.save(reqwest::Method::PUT, "/1", edit).await;
    assert_eq!(status, 200, "{body}");
    let poll = poll_until(&farm.host, |p| p["status"] == "ok").await;
    assert_eq!(poll["plots"], json!([2, 10, 13]));

    let respelled = json!({"areaPath": "Agents-Farm\\GREENHOUSE", "iteration": "any"});
    let (_, body) = farm.save(reqwest::Method::PUT, "/1", respelled).await;
    assert_eq!(body["project"]["areaPath"], "agents-farm\\Greenhouse");
    let snapshot = snapshot_until(&farm.host, |_| true).await;
    let poll = &snapshot["farm"]["polls"]["1"];
    assert_eq!(poll["plots"], json!([2, 10, 13]));

    let edit = json!({"areaPath": "agents-farm\\Barn"});
    farm.save(reqwest::Method::PUT, "/1", edit).await;
    let poll = poll_until(&farm.host, |p| p["status"] == "failed").await;
    assert_eq!(poll["plots"], json!([null]));
}

#[tokio::test]
async fn a_late_save_that_brings_the_old_area_back_polls_it_again() {
    let scenario = azure_scenario(&recorded_azure(), &[IN_SPRINT]);
    let farm = AzureFarm::start(scenario, 60_000).await;
    poll_until(&farm.host, |p| p["status"] == "ok").await;
    let [gate, asked] = ["gate", "asked"].map(|name| farm.host.fakes.path().join(name));
    let hold_the_first_auth_check = format!(
        "#!/bin/sh\ncase \"$*\" in *'$top=1 '*) test -f '{asked}' || {{ echo > '{asked}'; while ! test -f '{gate}'; do sleep 0.02; done; }};; esac\nexec '{}' \"$@\"\n",
        env!("CARGO_BIN_EXE_fake_az"),
        asked = asked.display(),
        gate = gate.display(),
    );
    farm.host.replace("az", &hold_the_first_auth_check);

    let another_save = async {
        wait_for(|| asked.exists()).await;
        let edit = json!({"areaPath": "agents-farm\\Barn"});
        let (status, body) = farm.save(reqwest::Method::PUT, "/1", edit).await;
        assert_eq!(status, 200, "{body}");
        // The Barn has no scripted poll.
        poll_until(&farm.host, |p| p["status"] == "failed").await;
        std::fs::write(&gate, "").unwrap();
    };
    let late_save = farm.save(reqwest::Method::PUT, "/1", json!({}));
    let ((status, body), ()) = tokio::join!(late_save, another_save);

    assert_eq!(status, 200, "{body}");
    assert_eq!(body["project"]["areaPath"], "agents-farm\\Greenhouse");
    poll_until(&farm.host, |p| p["status"] == "ok").await;
}

#[tokio::test]
async fn the_iteration_of_a_named_team_is_asked_of_that_team() {
    let mut scenario = azure_scenario(&recorded_azure(), &[IN_SPRINT]);
    for call in scenario["az"].as_array_mut().unwrap() {
        let args = call["args"].as_array_mut().unwrap();
        if args[5] == "wiql" {
            args.insert(10, "team=The Growers".into());
        }
    }
    let data = tempfile::tempdir().unwrap();
    let clone = clone_with_origin(Some(AZURE_ORIGIN));
    let host = Host::start_polling(data.path(), scenario, 60_000);
    let body = azure_body(clone.path(), &json!({"team": "The Growers"}));

    let (status, answer) = send(reqwest::Method::POST, &host, "/api/projects", &body).await;

    assert_eq!(
        (status, &answer["warning"]),
        (200, &Value::Null),
        "{answer}"
    );
    poll_until(&host, |p| p["status"] == "ok").await;
}

#[tokio::test]
async fn an_azure_devops_poll_that_fails_keeps_a_notice_until_a_good_one() {
    let failing = |call: usize, exit: i32, stderr: &str| {
        let mut scenario = azure_scenario(&recorded_azure(), &[IN_SPRINT]);
        scenario["az"][call]["exit"] = exit.into();
        scenario["az"][call]["stderr"] = stderr.into();
        scenario["az"][call]["stdout"] = "".into();
        scenario
    };
    let logged_out = "ERROR: Before you can run Azure DevOps commands, you need to run the login \
        command(az login if using AAD/MSA identity else az devops login if using PAT token)";
    let farm = AzureFarm::start(failing(0, 1, logged_out), 100).await;
    let notice = async |reason: &str| {
        let snapshot = snapshot_until(&farm.host, |s| s["inbox"][0]["reason"] == reason).await;
        assert_eq!(snapshot["inbox"].as_array().unwrap().len(), 1);
        snapshot["inbox"][0]["body"].as_str().unwrap().to_string()
    };

    let body = notice("auth failed").await;
    assert!(
        body.contains("az devops login") && !body.contains("gh"),
        "{body}"
    );

    // `az` prints nothing and exits 0.
    farm.host.script(&failing(1, 0, ""));
    let body = notice("poll failed").await;
    assert!(body.contains("unexpected az output"), "{body}");

    // A crashed `az` says why, then prints its traceback.
    let crashed = "ERROR: The command failed with an unexpected error. Here is the traceback:\n\
        ERROR: Connection broken\n\
        Traceback (most recent call last):\n  File \"cli.py\", line 233, in invoke\n\
        requests.exceptions.ChunkedEncodingError: Connection broken\n\
        To check existing issues, please visit: https://github.com/Azure/azure-cli/issues";
    farm.host.script(&failing(1, 1, crashed));
    let said_why = |s: &Value| {
        s["inbox"][0]["body"]
            .to_string()
            .contains("Connection broken")
    };
    let body = snapshot_until(&farm.host, said_why).await["inbox"][0]["body"].to_string();
    assert!(
        !body.contains("raceback") && !body.contains("cli.py"),
        "{body}"
    );

    // What the extension says when the server rejects a stored token.
    let rejected = "ERROR: The requested resource requires user authentication: \
        https://dev.azure.com/acme/agents-farm/_apis/wit/wiql";
    farm.host.script(&failing(0, 1, rejected));
    notice("auth failed").await;

    let mut empty = recorded_azure();
    empty["items"]["value"] = json!([]);
    empty["mine"]["workItems"] = json!([]);
    farm.host.script(&azure_scenario(&empty, &[IN_SPRINT]));
    let snapshot = snapshot_until(&farm.host, |s| s["inbox"] == json!([])).await;
    let poll = &snapshot["farm"]["polls"]["1"];
    assert_eq!(
        (&poll["status"], &poll["workItems"]),
        (&"ok".into(), &json!([]))
    );
}

#[tokio::test]
async fn an_unreadable_project_of_a_pull_request_is_asked_about_once() {
    let planted = format!("{IN_SPRINT}{PLANTED}");
    let scopes = [IN_SPRINT, &planted];
    let mut scenario = azure_scenario(&recorded_azure(), &scopes);
    let list = &mut scenario["az"][2];
    list["exit"] = 1.into();
    list["stdout"] = "".into();
    list["stderr"] = "ERROR: VS800075: The project with id \
        '00000000-0000-0000-0000-000000000001' does not exist, or you do not have permission to \
        access it."
        .into();
    let farm = AzureFarm::start(scenario, 100).await;

    let poll = poll_until(&farm.host, |p| p["status"] != "waiting").await;

    assert_eq!(poll["status"], "ok");
    assert_ne!(item(&poll, 2).unwrap()["state"], "drafted");

    // No answer for the list is left, so a poll that asks again fails and never shows the title.
    let renamed = azure_with(2, json!({"System.Title": "Renamed"}));
    let mut later = azure_scenario(&renamed, &scopes);
    later["az"].as_array_mut().unwrap().remove(2);
    farm.host.script(&later);
    let is_renamed = |p: &Value| item(p, 2).is_some_and(|w| w["title"] == "Renamed");
    let poll = poll_until(&farm.host, is_renamed).await;

    assert_eq!(poll["status"], "ok");
    assert_ne!(item(&poll, 2).unwrap()["state"], "drafted");
    let errors = farm.host.errors.lock().unwrap();
    assert_eq!(errors.matches("left out the pull requests").count(), 1);
}

#[tokio::test]
async fn another_error_of_the_pull_request_list_fails_the_poll() {
    let mut scenario = azure_scenario(&recorded_azure(), &[IN_SPRINT]);
    let list = &mut scenario["az"][2];
    list["exit"] = 1.into();
    list["stdout"] = "".into();
    list["stderr"] = "ERROR: Operation returned a 503 status code.".into();
    let farm = AzureFarm::start(scenario, 60_000).await;

    let poll = poll_until(&farm.host, |p| p["status"] != "waiting").await;

    assert_eq!(poll["status"], "failed");
}

#[tokio::test]
async fn an_azure_devops_poll_reads_past_every_cap() {
    let all: Vec<i64> = (1..=5_001).collect();
    let scope = format!("({IN_SPRINT})");
    let mut scenario = azure_scenario(&recorded_azure(), &[]);
    let calls = scenario["az"].as_array_mut().unwrap();
    calls.push(wiql(&scope, 0, 1, &[1]));
    calls.push(wiql(&scope, 0, 5_000, &all[..5_000]));
    calls.push(wiql(&scope, 5_000, 5_000, &all[5_000..]));
    let of_me = format!("{scope} AND [System.AssignedTo] = @Me");
    calls.push(wiql(&of_me, 0, 5_000, &[]));
    for ids in all.chunks(200) {
        let items: Vec<Value> = ids
            .iter()
            .map(|id| {
                json!({"id": id, "rev": 1, "fields": {
                    "System.WorkItemType": "Task", "System.State": "To Do", "System.Title": "T",
                }})
            })
            .collect();
        let batch = json!({"ids": ids, "$expand": "relations", "errorPolicy": "omit"});
        calls.push(az_invoke(
            "workItemsBatch",
            &[],
            batch,
            &json!({"value": items}),
        ));
    }
    let farm = AzureFarm::start(scenario, 60_000).await;

    let poll = poll_until(&farm.host, |p| p["status"] != "waiting").await;

    assert_eq!(poll["status"], "ok");
    assert_eq!(poll["workItems"].as_array().unwrap().len(), 5_001);
}

#[tokio::test]
async fn refresh_rereads_one_azure_devops_work_item() {
    let farm = AzureFarm::start(azure_scenario(&recorded_azure(), &[IN_SPRINT]), 60_000).await;
    poll_until(&farm.host, |p| p["status"] == "ok").await;
    let refresh = async |number: i64| {
        let path = format!("/api/projects/1/work-items/{number}/refresh");
        send(reqwest::Method::POST, &farm.host, &path, &json!({})).await
    };
    let scope = |number: i64| format!("({IN_SPRINT}{PLANTED}) AND [System.Id] = {number}");
    let mut one = azure_with(3, json!({"System.Title": "Renamed"}));
    let items = one["items"]["value"].as_array_mut().unwrap();
    items.retain(|w| w["id"] == 3);
    let mut scenario = azure_scenario(&one, &[]);
    let calls = scenario["az"].as_array_mut().unwrap();
    for (number, found) in [(3, &[3][..]), (9, &[])] {
        let of_me = format!("{} AND [System.AssignedTo] = @Me", scope(number));
        calls.push(wiql(&scope(number), 0, 5_000, found));
        calls.push(wiql(&of_me, 0, 5_000, found));
    }
    farm.host.script(&scenario);

    // Work item 9 left the scope.
    for number in [3, 9] {
        let (status, answer) = refresh(number).await;
        assert_eq!(status, 200, "{answer}");
    }

    let poll = poll_until(&farm.host, |p| item(p, 9).is_none()).await;
    assert_eq!(item(&poll, 3).unwrap()["title"], "Renamed");
    assert_eq!(poll["workItems"].as_array().unwrap().len(), 9);
}

struct Board {
    host: Host,
    fake: &'static str,
    /// In the arguments of one call of each poll.
    read: &'static str,
    good: Value,
    renamed: Value,
    _folders: [tempfile::TempDir; 2],
}

impl Board {
    async fn both(poll_interval_ms: u64) -> [Board; 2] {
        let data = tempfile::tempdir().unwrap();
        let good = poll_scenario(&RECORDED_ISSUES, 0);
        let host = Host::start_polling(data.path(), good.clone(), poll_interval_ms);
        let clone = add_this_repo(&host).await;
        let renamed = issues_with(&[(38, json!({"title": "Renamed"}))]);
        let github = Board {
            host,
            fake: "gh",
            read: "operationName=Issues",
            good,
            renamed: poll_scenario(&renamed, 0),
            _folders: [data, clone],
        };

        let planted = format!("{IN_SPRINT}{PLANTED}");
        let scenario = |recorded: &Value| azure_scenario(recorded, &[IN_SPRINT, &planted]);
        let good = scenario(&recorded_azure());
        let farm = AzureFarm::start(good.clone(), poll_interval_ms).await;
        let azure = Board {
            host: farm.host,
            fake: "az",
            read: "workItemTypes",
            good,
            renamed: scenario(&azure_with(3, json!({"System.Title": "Renamed"}))),
            _folders: [farm.data, farm.clone],
        };
        for board in [&github, &azure] {
            poll_until(&board.host, |p| p["status"] == "ok").await;
        }
        [github, azure]
    }

    async fn refresh(&self) -> (u16, Value) {
        refresh_project(&self.host).await
    }

    async fn poll(&self) -> Value {
        poll_until(&self.host, |_| true).await
    }

    /// Since the fake was held.
    fn polls(&self) -> usize {
        self.host.held_calls().matches(self.read).count()
    }
}

async fn refresh_project(host: &Host) -> (u16, Value) {
    let path = "/api/projects/1/poll";
    send(reqwest::Method::POST, host, path, &json!({})).await
}

fn has_renamed(poll: &Value) -> bool {
    let items = poll["workItems"].as_array().unwrap();
    items.iter().any(|w| w["title"] == "Renamed")
}

#[tokio::test]
async fn refresh_of_a_project_polls_at_once_and_restarts_its_timer() {
    let refreshed = async |board: &Board| {
        let plots = board.poll().await["plots"].clone();
        tokio::time::sleep(Duration::from_secs(3)).await;
        board.host.let_go();
        board.host.hold(board.fake);
        board.host.script(&board.renamed);

        assert_eq!(board.refresh().await, (200, json!({})));

        let poll = board.poll().await;
        assert!(has_renamed(&poll), "the answer comes after the poll");
        assert_eq!((&poll["plots"], &poll["reading"]), (&plots, &json!(false)));
        // The timer from before the press would have ended by now.
        tokio::time::sleep(Duration::from_millis(3_500)).await;
        assert_eq!(board.polls(), 1);
        wait_for(|| board.polls() == 2).await;
    };
    let [github, azure] = Board::both(5_000).await;
    tokio::join!(refreshed(&github), refreshed(&azure));
}

#[tokio::test]
async fn refresh_of_a_project_during_a_poll_starts_no_second_one() {
    for board in Board::both(60_000).await {
        board.host.hold(board.fake);
        let second = async {
            wait_for(|| board.polls() == 1).await;
            assert_eq!(board.poll().await["reading"], true);
            let let_go = async {
                tokio::time::sleep(Duration::from_millis(200)).await;
                board.host.let_go();
            };
            tokio::join!(board.refresh(), let_go).0
        };

        let (first, second) = tokio::join!(board.refresh(), second);

        assert_eq!([first, second], [(200, json!({})), (200, json!({}))]);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(board.polls(), 1);
        assert_eq!(board.poll().await["reading"], false);
    }
}

#[tokio::test]
async fn refresh_of_a_project_during_a_timed_poll_waits_for_that_one() {
    for board in Board::both(1_000).await {
        // Right after a poll, since a fake that is just starting cannot be replaced.
        poll_until(&board.host, |p| p["reading"] == true).await;
        poll_until(&board.host, |p| p["reading"] == false).await;
        board.host.hold(board.fake);
        wait_for(|| board.polls() == 1).await;
        assert_eq!(board.poll().await["reading"], true);

        let let_go = async {
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(board.polls(), 1);
            board.host.let_go();
        };
        let (answer, ()) = tokio::join!(board.refresh(), let_go);

        assert_eq!(answer, (200, json!({})));
    }
}

#[tokio::test]
async fn a_failed_refresh_of_a_project_answers_the_error_and_raises_the_notice_of_a_poll() {
    for board in Board::both(60_000).await {
        let mut failing = board.good.clone();
        failing[board.fake][0]["exit"] = 1.into();
        failing[board.fake][0]["stderr"] = "connection refused\n".into();
        board.host.script(&failing);

        let refused = json!({"error": "connection refused"});
        assert_eq!(board.refresh().await, (502, refused));

        let snapshot = snapshot_until(&board.host, |_| true).await;
        assert_eq!(snapshot["farm"]["polls"]["1"]["status"], "failed");
        assert_eq!(snapshot["inbox"].as_array().unwrap().len(), 1);
        assert_eq!(snapshot["inbox"][0]["reason"], "poll failed");
        assert_eq!(snapshot["inbox"][0]["body"], "connection refused");

        board.host.script(&board.good);
        assert_eq!(board.refresh().await, (200, json!({})));
        let snapshot = snapshot_until(&board.host, |_| true).await;
        assert_eq!(snapshot["farm"]["polls"]["1"]["status"], "ok");
        assert_eq!(snapshot["inbox"], json!([]));
    }
}

#[tokio::test]
async fn refresh_of_a_project_works_with_tracker_writes_off_and_writes_nothing() {
    for board in Board::both(60_000).await {
        let env_file = board.host.fakes.path().join(".env");
        std::fs::write(env_file, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
        board.host.script(&board.renamed);

        assert_eq!(board.refresh().await, (200, json!({})));

        assert!(has_renamed(&board.poll().await));
        assert!(board.host.calls(board.fake).is_empty());
    }
}

#[tokio::test]
async fn refresh_of_an_unknown_project_answers_404() {
    let data = tempfile::tempdir().unwrap();
    let host = Host::start(data.path());
    let refused = json!({"error": "no such project"});
    assert_eq!(refresh_project(&host).await, (404, refused));
}

const SEED: i64 = 1;
const SEED_BRANCH: &str = "feat/1-water-the-seedlings-on-a-timer";

/// The recorded poll with work item 1 alone, in its third revision. `owner` is `me`, or anyone, or
/// empty.
fn azure_seed(state: &str, tags: &str, owner: &str) -> Value {
    let assigned = (!owner.is_empty()).then(|| json!({"displayName": owner}));
    let fields = json!({"System.State": state, "System.Tags": tags, "System.AssignedTo": assigned});
    let mut recorded = azure_with(SEED, fields);
    let items = recorded["items"]["value"].as_array_mut().unwrap();
    items.retain(|w| w["id"] == SEED);
    items[0]["rev"] = 3.into();
    let mine: &[i64] = if owner == "me" { &[SEED] } else { &[] };
    let mine: Vec<_> = mine.iter().map(|id| json!({"id": id})).collect();
    recorded["mine"]["workItems"] = mine.into();
    recorded
}

/// Answers for the polls, for the reads of work item 1 alone, and for `writes`. Any other write
/// fails.
fn azure_run_scenario(recorded: &Value, writes: &[Value], claude: &Value) -> Value {
    let planted = format!("{IN_SPRINT} OR [System.Id] IN ({SEED})");
    let mut scenario = azure_scenario(recorded, &[IN_SPRINT, &planted]);
    let calls = scenario["az"].as_array_mut().unwrap();
    calls.push(azure_threads(&json!([])));
    let one = format!("[System.Id] = {SEED}");
    for scope in [&format!("({IN_SPRINT}) AND {one}"), &one] {
        let of_me = format!("{scope} AND [System.AssignedTo] = @Me");
        calls.push(wiql(scope, 0, 5_000, &ids(&recorded["items"]["value"])));
        calls.push(wiql(&of_me, 0, 5_000, &ids(&recorded["mine"]["workItems"])));
    }
    calls.extend_from_slice(writes);
    scenario["claude"] = json!({"replay": CLAUDE_RECORDING, "asks": false});
    let claude = claude.as_object().unwrap().clone();
    scenario["claude"].as_object_mut().unwrap().extend(claude);
    scenario
}

/// The comment threads of the pull request that `with_pull_request` links as number 1.
fn azure_threads(threads: &Value) -> Value {
    let args = [
        "devops",
        "invoke",
        "--area",
        "git",
        "--resource",
        "pullRequestThreads",
        "--api-version",
        "7.1",
        "--route-parameters",
        "project=00000000-0000-0000-0000-000000000001",
        "repositoryId=00000000-0000-0000-0000-000000000002",
        "pullRequestId=1",
    ];
    az_call(&args, Value::Null, &json!({"value": threads}))
}

/// An `az boards work-item update` that answers with the work item of `after`.
fn az_update(changes: &[&str], after: &Value) -> Value {
    let args = [&["boards", "work-item", "update", "--id", "1"], changes].concat();
    let mut answer = after["items"]["value"][0].clone();
    // The command names no relations, whether the work item has any or not.
    answer["relations"] = Value::Null;
    az_call(&args, Value::Null, &answer)
}

fn set_tags(tags: &str) -> Value {
    json!({"op": "replace", "path": "/fields/System.Tags", "value": tags})
}

fn set_field(field: &str, value: &str) -> Value {
    json!({"op": "add", "path": format!("/fields/System.{field}"), "value": value})
}

/// An update of revision `rev` through the `batch` resource, which exits 0 whatever `code` says.
fn az_patch(rev: i64, changes: &[Value], code: i64, answer: &Value) -> Value {
    let mut patch = vec![json!({"op": "test", "path": "/rev", "value": rev})];
    patch.extend_from_slice(changes);
    let request = json!([{
        "method": "PATCH",
        "uri": "/_apis/wit/workitems/1?api-version=7.1",
        "headers": {"Content-Type": "application/json-patch+json"},
        "body": patch,
    }]);
    let args = ["devops", "invoke", "--area", "wit", "--resource", "batch"];
    let args = [&args[..], &["--api-version", "7.1"]].concat();
    let answer = json!({"value": [{"code": code, "headers": {}, "body": answer.to_string()}]});
    az_call(&args, request, &answer)
}

struct AzureRuns {
    farm: AzureFarm,
    remote: tempfile::TempDir,
}

impl AzureRuns {
    async fn start(scenario: Value) -> AzureRuns {
        let farm = AzureFarm::start(scenario, 100).await;
        let remote = tempfile::tempdir().unwrap();
        git(remote.path(), &["init", "-q", "--bare", "-b", "main"]);
        let clone = farm.clone.path();
        git(clone, &["commit", "-q", "--allow-empty", "-m", "first"]);
        // The project needs its Azure DevOps origin when it is saved, and git a local one after.
        let url = remote.path().to_str().unwrap();
        git(clone, &["remote", "set-url", "origin", url]);
        git(clone, &["push", "-q", "origin", "HEAD:main"]);
        poll_until(&farm.host, |p| p["status"] == "ok").await;
        AzureRuns { farm, remote }
    }

    async fn command(&self, command: &str, body: &Value) -> (u16, Value) {
        let path = format!("/api/projects/1/work-items/{SEED}/{command}");
        send(reqwest::Method::POST, &self.farm.host, &path, body).await
    }

    async fn until(&self, state: &str, active: bool) -> Value {
        poll_until(&self.farm.host, |poll| {
            item(poll, SEED.unsigned_abs()).is_some_and(|w| {
                w["state"] == state && w["agentActive"] == active && w["pending"] == false
            })
        })
        .await
    }

    async fn until_run_is(&self, state: &str) {
        let run = |p: &Value| p["runs"]["1"][0]["state"] == state;
        poll_until(&self.farm.host, run).await;
    }

    /// Every write in order: the flags of an `update`, or the changes of a patch.
    fn writes(&self) -> Vec<Value> {
        let calls = self.farm.host.calls("az");
        let write = |call: &Value| match call["input"][0]["body"].as_array() {
            Some(patch) => json!(patch[1..]),
            None => {
                let args = call["az"].as_array().unwrap();
                let end = args.iter().position(|a| a == "--org").unwrap();
                json!(args[3..end])
            }
        };
        calls.iter().map(write).collect()
    }

    fn worktrees(&self) -> usize {
        let list = git(self.farm.clone.path(), &["worktree", "list"]);
        list.lines().count() - 1
    }

    fn prompts(&self) -> Vec<String> {
        let stdin = self.farm.host.calls("stdin");
        let contents = stdin.iter().map(|c| &c["stdin"]["message"]["content"]);
        contents
            .filter_map(|c| c.as_str().map(String::from))
            .collect()
    }

    fn fake_file(&self, name: &str) -> String {
        self.farm.host.fakes.path().join(name).display().to_string()
    }
}

/// The recorded kind of work item 1 with the states of a process that an organization changed.
fn with_states(mut recorded: Value, states: &[(&str, &str)]) -> Value {
    let kinds = recorded["kinds"]["value"].as_array_mut().unwrap();
    let kind = kinds
        .iter_mut()
        .find(|k| k["name"] == "Product Backlog Item");
    let states = states
        .iter()
        .map(|(name, category)| json!({"name": name, "category": category}));
    kind.unwrap()["states"] = states.collect();
    recorded
}

#[tokio::test]
async fn an_azure_devops_run_start_claims_moves_and_untags_in_two_updates() {
    let states = [
        ("Idea", "Proposed"),
        ("Digging", "InProgress"),
        ("Watering", "InProgress"),
        ("In review", "Resolved"),
    ];
    let claim = ["--assigned-to", "me"];
    let digging = ["--state", "Digging"];
    for (command, state, tags, owner, update, moved_to, tags_left) in [
        (
            "work",
            "Idea",
            "irrigation; ready-for-agent; needs-info",
            "",
            [&claim[..], &digging].concat(),
            "Digging",
            Some("irrigation; needs-info"),
        ),
        (
            "work",
            "Idea",
            "irrigation",
            "me",
            digging.to_vec(),
            "Digging",
            None,
        ),
        (
            "work",
            "In review",
            "",
            "me",
            digging.to_vec(),
            "Digging",
            None,
        ),
        (
            "work",
            "Watering",
            "ready-for-human",
            "me",
            vec![],
            "Watering",
            Some(""),
        ),
        ("work", "Watering", "", "", claim.to_vec(), "Watering", None),
        (
            "triage",
            "Idea",
            "ready-for-human; needs-info",
            "",
            claim.to_vec(),
            "Idea",
            Some("needs-info"),
        ),
    ] {
        let seed = with_states(azure_seed(state, tags, owner), &states);
        let mut claimed = with_states(azure_seed(moved_to, tags, "me"), &states);
        let mut writes = vec![];
        if !update.is_empty() {
            claimed["items"]["value"][0]["rev"] = 4.into();
            writes.push(az_update(&update, &claimed));
        }
        let rev = claimed["items"]["value"][0]["rev"].as_i64().unwrap();
        writes.extend(tags_left.map(|left| az_patch(rev, &[set_tags(left)], 200, &json!({}))));
        let claude = json!({"until": "/never"});
        let runs = AzureRuns::start(azure_run_scenario(&seed, &writes, &claude)).await;

        let (status, body) = runs.command(command, &run_settings()).await;

        assert_eq!(status, 200, "{command} of {state}: {body}");
        let mut expected = vec![];
        if !update.is_empty() {
            expected.push(json!([&["--id", "1"], &update[..]].concat()));
        }
        expected.extend(tags_left.map(|left| json!([set_tags(left)])));
        assert_eq!(runs.writes(), expected, "{command} of {state}");
        assert_eq!(runs.worktrees(), 1);
    }
}

/// `call`, after which the reads find what the scenario file `next` says.
fn then(mut call: Value, next: &str) -> Value {
    call["then"] = next.into();
    call
}

fn with_rev(mut recorded: Value, rev: i64) -> Value {
    recorded["items"]["value"][0]["rev"] = rev.into();
    recorded
}

fn with_pull_request(mut recorded: Value, number: i64) -> Value {
    let url = format!(
        "vstfs:///Git/PullRequestId/00000000-0000-0000-0000-000000000001%2f\
         00000000-0000-0000-0000-000000000002%2f{number}"
    );
    recorded["items"]["value"][0]["relations"] = json!([
        {"rel": "ArtifactLink", "url": url, "attributes": {"name": "Pull Request"}}
    ]);
    recorded
}

const CLAIM_AND_COMMIT: [&str; 4] = ["--assigned-to", "me", "--state", "Committed"];

impl AzureRuns {
    fn put(&self, file: &str, scenario: &Value) {
        std::fs::write(self.fake_file(file), scenario.to_string()).unwrap();
    }

    fn branches(&self) -> String {
        git(self.farm.clone.path(), &["branch", "--list", "*/1-*"])
    }

    async fn error_of(&self, command: &str, body: &Value) -> String {
        let (status, body) = self.command(command, body).await;
        assert_eq!(status, 502, "{body}");
        body["error"].as_str().unwrap().into()
    }

    async fn move_to(&self, action: &str) -> (u16, Value) {
        self.command("move", &json!({ "action": action })).await
    }
}

/// Whether a `Bash(...)` rule of the agent matches the whole command, as the CLI matches it.
fn is_denied(agent: &Value, command: &str) -> bool {
    fn matches(rule: &str, command: &str) -> bool {
        match rule.split_once('*') {
            None => rule == command,
            Some((start, rest)) => command.strip_prefix(start).is_some_and(|after| {
                let mut ends = (0..=after.len()).filter(|i| after.is_char_boundary(*i));
                ends.any(|i| matches(rest, &after[i..]))
            }),
        }
    }
    // The real CLI matches a here-string but drops a heredoc, operator and all.
    let command = command.split("<<'").next().unwrap();
    let rules = agent["claude"].as_array().unwrap().iter();
    let mut rules = rules.filter_map(|r| r.as_str()?.strip_prefix("Bash(")?.strip_suffix(')'));
    rules.any(|rule| matches(rule, command))
}

/// The `az` and `git push` commands that a prompt names, those that span lines too.
fn commands_in(prompt: &str) -> Vec<&str> {
    let inline = prompt.split('`').skip(1).step_by(2);
    let blocks = prompt.split("\n\n").filter(|b| b.starts_with("az "));
    let starts = |c: &&str| c.starts_with("az ") && c.contains("--") || c.starts_with("git push ");
    inline.chain(blocks).filter(starts).collect()
}

#[tokio::test]
async fn a_planted_azure_devops_work_item_goes_through_every_stage_to_a_draft_pull_request() {
    let seed = azure_seed("New", "ready-for-agent", "");
    let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
    let drafted = with_pull_request(with_rev(azure_seed("Committed", "", "me"), 6), 1);
    let runs = AzureRuns::start(azure_run_scenario(&seed, &[], &json!({}))).await;
    let link = format!("{AZURE_URL}/_git/agents-farm/pullrequest/1");
    let open = format!(
        "git push -q -u origin {SEED_BRANCH} && mv {} {}",
        runs.fake_file("drafted.json"),
        runs.fake_file("scenario.json"),
    );
    let done = json!({"status": "done", "summary": "Opened.", "pullRequest": link});
    let claude = working(json!({"draft-pr": {"run": open, "outcome": done}}));
    runs.put("drafted.json", &azure_run_scenario(&drafted, &[], &claude));
    runs.farm.host.script(&{
        let writes = [
            az_update(&CLAIM_AND_COMMIT, &claimed),
            az_patch(4, &[set_tags("")], 200, &json!({})),
        ];
        azure_run_scenario(&seed, &writes, &claude)
    });

    let (status, body) = runs.command("work", &run_settings()).await;

    assert_eq!(status, 200, "{body}");
    runs.until_run_is("finished").await;
    runs.until("drafted", false).await;
    let pushed = git(runs.remote.path(), &["branch", "--list", SEED_BRANCH]);
    assert!(!pushed.is_empty());
    let prompts = runs.prompts();
    let agents = runs.farm.host.calls("claude");
    assert_eq!(prompts.len(), STAGES.len());
    let item = format!(
        "work item #1 of the Azure DevOps project agents-farm ({AZURE_URL}/_workitems/edit/1)"
    );
    for (prompt, agent) in prompts.iter().zip(&agents) {
        assert!(prompt.contains(&item), "{prompt}");
        assert!(!prompt.contains("`gh ") && !prompt.contains("Fixes "));
        let commands = commands_in(prompt);
        assert!(commands[0].starts_with("az boards work-item show --id 1 "));
        for command in commands {
            assert!(!is_denied(agent, command), "{command}");
        }
    }
    let on =
        format!("--project 'agents-farm' --repository 'agents-farm' --source-branch {SEED_BRANCH}");
    for command in [
        format!("git push -u origin {SEED_BRANCH}"),
        format!("az repos pr list {on} --status active"),
        format!("az repos pr create --draft true {on} --work-items 1"),
        "az repos pr work-item add --id <pull request id> --work-items 1".into(),
    ] {
        let named = commands_in(&prompts[3]);
        assert!(named.iter().any(|c| c.starts_with(&command)), "{command}");
    }
    assert!(prompts[3].contains(&format!("{AZURE_URL}/_git/agents-farm/pullrequest/")));
}

#[tokio::test]
async fn only_a_completed_azure_devops_pull_request_tears_down() {
    for (status, reason) in [("completed", None), ("abandoned", Some("teardown due"))] {
        let push = format!("git push -q -u origin {SEED_BRANCH}");
        let claude = working(json!({"implement": {"run": COMMIT}, "draft-pr": {"run": push}}));
        let started = azure_seed("Committed", "", "me");
        let runs = AzureRuns::start(azure_run_scenario(&started, &[], &claude)).await;
        assert_eq!(runs.command("work", &run_settings()).await.0, 200);
        runs.until_run_is("finished").await;
        let (clone, data) = (runs.farm.clone.path(), runs.farm.data.path());
        let worktree = worktree_in(clone, data, "work", (1, "acme-agents-farm"));
        let head = git(&worktree, &["rev-parse", "HEAD"]);

        let mut done = with_pull_request(azure_seed("Done", "", "me"), 1);
        done["prs"] = json!([]);
        let shown = json!({"pullRequestId": 1, "status": status, "isDraft": false,
            "lastMergeSourceCommit": {"commitId": head, "url": "https://dev.azure.com/acme"}});
        let show = az_call(&["repos", "pr", "show", "--id", "1"], Value::Null, &shown);
        runs.farm
            .host
            .script(&azure_run_scenario(&done, &[show], &json!({})));

        let settled = |s: &Value| {
            let raised = s["inbox"].as_array().unwrap().iter();
            let raised: Vec<_> = raised.map(|n| n["reason"].as_str()).collect();
            let gone = s["farm"]["polls"]["1"]["worktrees"] == json!({});
            gone == reason.is_none() && raised.contains(&reason) == reason.is_some()
        };
        snapshot_until(&runs.farm.host, settled).await;
        assert_eq!(worktree.exists(), reason.is_some(), "{status}");
    }
}

#[tokio::test]
async fn no_azure_devops_agent_may_do_what_the_factory_never_does() {
    let claude = json!({"until": "/never"});
    let writes = [az_update(
        &["--assigned-to", "me"],
        &azure_seed("New", "", "me"),
    )];
    let scenario = azure_run_scenario(&azure_seed("New", "", ""), &writes, &claude);
    let runs = AzureRuns::start(scenario).await;

    assert_eq!(runs.command("triage", &run_settings()).await.0, 200);

    wait_for(|| !runs.farm.host.calls("stdin").is_empty()).await;
    let agent = &runs.farm.host.calls("claude")[0];
    let prompt = &runs.prompts()[0];
    assert!(prompt.starts_with(&format!(
        "/mattpocock-skills:triage Triage work item #1 of the Azure DevOps project agents-farm \
         ({AZURE_URL}/_workitems/edit/1), and only that work item."
    )));
    assert!(!prompt.contains("`gh "), "{prompt}");
    let named = commands_in(prompt);
    for part in [
        "work-item show",
        "--resource batch",
        "format=markdown --http-method POST",
    ] {
        assert!(named.iter().any(|c| c.contains(part)), "{part}: {named:?}");
    }
    for command in &named {
        assert!(!is_denied(agent, command), "{command}");
    }
    let batch = named.iter().find(|c| c.contains("--resource batch"));
    let set_state = batch.unwrap().replace("System.Tags", "System.State");
    let delete = batch.unwrap().replace("\"PATCH\"", "\"DELETE\"");
    for command in [
        &set_state,
        &delete,
        "az rest --method patch --url https://dev.azure.com/acme",
        "az repos pr update --id 1 --status completed",
        "az repos pr create --auto-complete true",
        "az boards work-item update --id 1 --state Done",
        "az boards work-item update --id 1 --fields System.State=Done",
        "az repos pr update --id 1 --status abandoned",
        "az devops invoke --area git --resource pullRequests --http-method PATCH --in-file a",
        "az devops invoke --http-method=PATCH --resource pullRequestThreads --area=git",
        "az devops invoke --area 'git' --resource pullRequests --http-method PATCH --in-file a",
        "az devops invoke --http-method PATCH --area \"git\" --resource pullRequestThreads",
        "az devops invoke --area wit --resource workItems --http-method DELETE",
        "az devops invoke --area wit --resource workItems --http-method=DELETE",
        "az devops invoke --area wit --resource workItems --http-method delete",
        "az devops invoke --area wit --resource workItems --http-method=delete",
        "az repos ref create --name heads/other --object-id 1",
        "az repos ref delete --name heads/other --object-id 1",
        "az repos pr update --id 1 --draft false",
    ] {
        assert!(is_denied(agent, command), "{command}");
    }
}

#[tokio::test]
async fn a_blocked_azure_devops_transition_starts_no_run_and_leaves_nothing_written() {
    let mut blocked = az_update(&CLAIM_AND_COMMIT, &azure_seed("New", "", ""));
    blocked["exit"] = 1.into();
    blocked["stderr"] = "ERROR: The field 'State' contains the value 'Committed' that is not in \
        the list of supported values"
        .into();
    let seed = azure_seed("New", "ready-for-agent", "");
    let runs = AzureRuns::start(azure_run_scenario(&seed, &[blocked], &json!({}))).await;

    let error = runs.error_of("work", &run_settings()).await;

    assert!(error.contains("not in the list of supported"), "{error}");
    let update = [&["--id", "1"], &CLAIM_AND_COMMIT[..]].concat();
    assert_eq!(runs.writes(), [json!(update)]);
    let poll = runs.until("ready-for-agent", false).await;
    assert_eq!(poll["runs"], json!({}));
    assert_eq!(
        (runs.worktrees(), runs.branches()),
        (0, String::new()),
        "the cut is undone"
    );
}

#[tokio::test]
async fn a_failed_tag_removal_takes_the_claim_and_the_state_back() {
    let refused = json!({"errorMessage": "TF401320: Rule Error for field Tags."});
    let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
    let undo = [set_field("AssignedTo", ""), set_field("State", "New")];
    let moved_on = with_rev(azure_seed("Done", "ready-for-agent", "octocat"), 5);
    for (now, undone) in [(&claimed, Some((4, &undo))), (&moved_on, None)] {
        let after = undone.map(|(rev, undo)| az_patch(rev, undo, 200, &json!({})));
        let writes = [
            az_update(&CLAIM_AND_COMMIT, &claimed),
            then(az_patch(4, &[set_tags("")], 400, &refused), "claimed.json"),
        ];
        let seed = azure_seed("New", "ready-for-agent", "");
        let runs = AzureRuns::start(azure_run_scenario(&seed, &writes, &json!({}))).await;
        let after: Vec<Value> = after.into_iter().collect();
        runs.put("claimed.json", &azure_run_scenario(now, &after, &json!({})));

        let error = runs.error_of("work", &run_settings()).await;

        assert_eq!(error, "TF401320: Rule Error for field Tags.");
        let mut expected = vec![
            json!([&["--id", "1"], &CLAIM_AND_COMMIT[..]].concat()),
            json!([set_tags("")]),
        ];
        expected.extend(undone.map(|(_, undo)| json!(undo)));
        assert_eq!(runs.writes(), expected);
        assert_eq!((runs.worktrees(), runs.branches()), (0, String::new()));
    }
}

#[tokio::test]
async fn a_state_that_cannot_go_back_does_not_keep_the_claim_of_a_failed_start() {
    let refused = json!({"errorMessage": "TF401320: Rule Error."});
    let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
    let undo = [set_field("AssignedTo", ""), set_field("State", "New")];
    let writes = [
        az_update(&CLAIM_AND_COMMIT, &claimed),
        then(az_patch(4, &[set_tags("")], 400, &refused), "claimed.json"),
    ];
    let seed = azure_seed("New", "ready-for-agent", "");
    let runs = AzureRuns::start(azure_run_scenario(&seed, &writes, &json!({}))).await;
    let undos = [
        az_patch(4, &undo, 400, &refused),
        az_patch(4, &undo[..1], 200, &json!({})),
    ];
    let claimed = azure_run_scenario(&claimed, &undos, &json!({}));
    runs.put("claimed.json", &claimed);

    runs.error_of("work", &run_settings()).await;

    assert_eq!(runs.writes().last(), Some(&json!(undo[..1])));
}

#[tokio::test]
async fn a_run_start_that_fails_after_its_write_went_through_takes_the_write_back() {
    let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
    let untagged = with_rev(azure_seed("Committed", "", "me"), 5);
    let lost = |mut call: Value, next: &str| {
        call["stdout"] = "".into();
        call["exit"] = 1.into();
        call["stderr"] = "ERROR: Connection aborted.".into();
        then(call, next)
    };
    let released = [set_field("AssignedTo", ""), set_field("State", "New")];
    let retagged = [&released[..], &[set_tags("ready-for-agent")]].concat();
    let update = || az_update(&CLAIM_AND_COMMIT, &claimed);
    let untag = az_patch(4, &[set_tags("")], 200, &json!({}));
    for (writes, now, undo) in [
        (
            vec![lost(update(), "now.json")],
            &claimed,
            released.to_vec(),
        ),
        (vec![update(), lost(untag, "now.json")], &untagged, retagged),
    ] {
        let seed = azure_seed("New", "ready-for-agent", "");
        let runs = AzureRuns::start(azure_run_scenario(&seed, &writes, &json!({}))).await;
        let rev = now["items"]["value"][0]["rev"].as_i64().unwrap();
        let taken_back = [az_patch(rev, &undo, 200, &json!({}))];
        runs.put(
            "now.json",
            &azure_run_scenario(now, &taken_back, &json!({})),
        );

        let error = runs.error_of("work", &run_settings()).await;

        assert!(error.contains("Connection aborted"), "{error}");
        assert_eq!(runs.writes().last(), Some(&json!(undo)));
    }
}

#[tokio::test]
async fn a_tag_that_someone_adds_at_the_same_moment_survives_the_run_start() {
    let bug = |mut recorded: Value| {
        recorded["items"]["value"][0]["fields"]["System.WorkItemType"] = "Bug".into();
        recorded
    };
    let seed = bug(azure_seed("New", "ready-for-agent", ""));
    let claimed = bug(with_rev(
        azure_seed("Committed", "ready-for-agent", "me"),
        4,
    ));
    let tagged = bug(with_rev(
        azure_seed("Committed", "frost; ready-for-agent", "me"),
        5,
    ));
    let stale = json!({"count": 1, "value": {"Message": "VS403351: Test Operation for path /rev"}});
    let claude = json!({"until": "/never"});
    let writes = [
        az_update(&CLAIM_AND_COMMIT, &claimed),
        then(az_patch(4, &[set_tags("")], 412, &stale), "tagged.json"),
    ];
    let runs = AzureRuns::start(azure_run_scenario(&seed, &writes, &claude)).await;
    let retry = [az_patch(5, &[set_tags("frost")], 200, &json!({}))];
    runs.put("tagged.json", &azure_run_scenario(&tagged, &retry, &claude));

    let (status, body) = runs.command("work", &run_settings()).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(runs.writes()[2], json!([set_tags("frost")]));
    let branch = "fix/1-water-the-seedlings-on-a-timer";
    assert!(runs.branches().contains(branch), "a Bug gets a fix branch");
}

#[tokio::test]
async fn a_run_start_ends_when_the_work_item_is_taken_or_closed_after_the_claim() {
    let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
    let stale = json!({"value": {"Message": "VS403351: Test Operation for path /rev"}});
    let (unassign, back) = (set_field("AssignedTo", ""), set_field("State", "New"));
    for (now, undo) in [
        (
            azure_seed("Committed", "ready-for-agent", "octocat"),
            vec![back.clone()],
        ),
        (
            azure_seed("Done", "ready-for-agent", "me"),
            vec![unassign.clone()],
        ),
        (
            azure_seed("Committed", "ready-for-agent; wontfix", "me"),
            vec![unassign, back],
        ),
    ] {
        let writes = [
            az_update(&CLAIM_AND_COMMIT, &claimed),
            then(az_patch(4, &[set_tags("")], 412, &stale), "now.json"),
        ];
        let seed = azure_seed("New", "ready-for-agent", "");
        let runs = AzureRuns::start(azure_run_scenario(&seed, &writes, &json!({}))).await;
        let undone = [az_patch(5, &undo, 200, &json!({}))];
        let now = azure_run_scenario(&with_rev(now, 5), &undone, &json!({}));
        runs.put("now.json", &now);

        let error = runs.error_of("work", &run_settings()).await;

        assert!(error.contains("at the same moment"), "{error}");
        assert_eq!(runs.writes()[2..], [json!(undo)]);
        assert_eq!((runs.worktrees(), runs.branches()), (0, String::new()));
    }
}

#[tokio::test]
async fn an_azure_devops_run_releases_its_own_claim_and_no_other() {
    let release = [set_field("AssignedTo", "")];
    let taken = azure_seed("New", "needs-info", "octocat");
    for (before, after, released) in [
        ("", azure_seed("New", "needs-info", "me"), true),
        ("", azure_seed("New", "ready-for-agent", "me"), false),
        ("", taken.clone(), false),
        ("", azure_seed("New", "wontfix", "me"), true),
        ("me", azure_seed("New", "needs-info", "me"), false),
    ] {
        let claim = az_update(&["--assigned-to", "me"], &azure_seed("New", "", "me"));
        let seed = azure_seed("New", "", before);
        let runs = AzureRuns::start(azure_run_scenario(&seed, &[], &json!({}))).await;
        let end = format!(
            "mv {} {}",
            runs.fake_file("after.json"),
            runs.fake_file("scenario.json"),
        );
        let patch = az_patch(3, &release, 200, &json!({}));
        runs.put(
            "after.json",
            &azure_run_scenario(&after, &[patch], &json!({})),
        );
        let start = azure_run_scenario(&seed, &[claim], &json!({"run": end, "result": done()}));
        runs.farm.host.script(&start);

        assert_eq!(runs.command("triage", &run_settings()).await.0, 200);

        // A poll that sees the other assignee before the agent ends stops the run.
        let over = if after == taken {
            "stopped"
        } else {
            "finished"
        };
        let ended =
            |p: &Value| [json!("finished"), json!(over)].contains(&p["runs"]["1"][0]["state"]);
        poll_until(&runs.farm.host, ended).await;
        let releases = runs
            .writes()
            .iter()
            .filter(|w| **w == json!(release))
            .count();
        assert_eq!(releases, usize::from(released), "{after}");
    }
}

#[tokio::test]
async fn an_azure_devops_run_can_be_stopped_after_its_project_moved_to_another_tracker() {
    let seed = azure_seed("New", "", "");
    let mine = azure_seed("New", "", "me");
    let claim = then(az_update(&["--assigned-to", "me"], &mine), "mine.json");
    let claude = json!({"until": "/never"});
    let runs = AzureRuns::start(azure_run_scenario(&seed, &[claim], &claude)).await;
    let release = [set_field("AssignedTo", "")];
    let released = az_patch(3, &release, 200, &json!({}));
    let mine = azure_run_scenario(&mine, &[released], &claude);
    runs.put("mine.json", &mine);
    assert_eq!(runs.command("triage", &run_settings()).await.0, 200);
    let of_the_run = async |command: &str| {
        let path = format!("/api/runs/1/{command}");
        send(reqwest::Method::POST, &runs.farm.host, &path, &json!({})).await
    };
    assert_eq!(of_the_run("pause").await.0, 200);
    let clone = runs.farm.clone.path();
    git(clone, &["remote", "set-url", "origin", AZURE_ORIGIN]);
    let other = json!({
        "trackerUrl": "https://dev.azure.com/acme/other",
        "areaPath": "other\\Orchard",
        "team": "Orchard",
    });
    let (status, body) = runs.farm.save(reqwest::Method::PUT, "/1", other).await;
    assert_eq!(status, 200, "{body}");

    let (status, body) = of_the_run("stop").await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(runs.writes().last(), Some(&json!(release)));
}

#[tokio::test]
async fn each_move_writes_to_azure_devops_once() {
    let publish = |id: &str, draft: &str| {
        let args = ["repos", "pr", "update", "--id", id, "--draft", draft];
        let written = json!(["--id", id, "--draft", draft]);
        (az_call(&args, Value::Null, &json!({})), written)
    };
    let patch = |change: Value| {
        (
            az_patch(3, std::slice::from_ref(&change), 200, &json!({})),
            json!([change]),
        )
    };
    let committed = || azure_seed("Committed", "", "me");
    // The recorded poll has pull request 1 as a draft and 2 published.
    for (action, item, (call, written)) in [
        (
            "ready-for-agent",
            azure_seed("New", "irrigation; needs-info", ""),
            patch(set_tags("irrigation; ready-for-agent")),
        ),
        (
            "ready-for-human",
            azure_seed("New", "ready-for-agent; irrigation", ""),
            patch(set_tags("irrigation; ready-for-human")),
        ),
        (
            "new",
            azure_seed("New", "ready-for-agent; irrigation; needs-info", ""),
            patch(set_tags("irrigation; needs-info")),
        ),
        (
            "publish",
            with_pull_request(committed(), 1),
            publish("1", "false"),
        ),
        (
            "unpublish",
            with_pull_request(committed(), 2),
            publish("2", "true"),
        ),
        ("send-back", committed(), patch(set_field("State", "New"))),
        (
            "send-back",
            azure_seed("Committed", "needs-info", ""),
            patch(set_field("State", "New")),
        ),
    ] {
        let runs = AzureRuns::start(azure_run_scenario(&item, &[call], &json!({}))).await;
        let refused = MOVES.into_iter().find(|m| match action {
            "publish" | "unpublish" => *m == "send-back",
            _ => *m == "publish",
        });
        assert_eq!(runs.move_to(refused.unwrap()).await.0, 409);

        let (status, body) = runs.move_to(action).await;

        assert_eq!(status, 200, "{action}: {body}");
        assert_eq!(runs.writes(), [written], "{action}");
        assert!(runs.farm.host.calls("claude").is_empty());
    }
}

#[tokio::test]
async fn a_move_that_an_edit_at_the_same_moment_overtakes_writes_nothing_more() {
    let stale = json!({"value": {"Message": "VS403351: Test Operation for path /rev"}});
    let change = [set_field("State", "New")];
    let send_back = then(az_patch(3, &change, 412, &stale), "done.json");
    let committed = azure_seed("Committed", "", "me");
    let runs = AzureRuns::start(azure_run_scenario(&committed, &[send_back], &json!({}))).await;
    let done = with_rev(azure_seed("Done", "", "me"), 4);
    runs.put("done.json", &azure_run_scenario(&done, &[], &json!({})));

    let (status, body) = runs.move_to("send-back").await;

    assert_eq!(status, 502, "{body}");
    assert_eq!(runs.writes().len(), 1);
    runs.until("done", false).await;
}

#[tokio::test]
async fn a_move_leaves_a_work_item_alone_that_was_hidden_at_the_same_moment() {
    let stale = json!({"value": {"Message": "VS403351: Test Operation for path /rev"}});
    let change = [set_tags("ready-for-agent")];
    for hidden in [
        azure_seed("New", "wontfix", ""),
        azure_seed("Removed", "", ""),
    ] {
        let retag = then(az_patch(3, &change, 412, &stale), "hidden.json");
        let seed = azure_seed("New", "", "");
        let runs = AzureRuns::start(azure_run_scenario(&seed, &[retag], &json!({}))).await;
        let hidden = azure_run_scenario(&with_rev(hidden, 4), &[], &json!({}));
        runs.put("hidden.json", &hidden);

        let (status, body) = runs.move_to("ready-for-agent").await;

        let error = body["error"].as_str().unwrap_or_default();
        assert!(error.contains("at the same moment"), "{status} {body}");
        assert_eq!(runs.writes().len(), 1);
    }
}

#[tokio::test]
async fn nothing_writes_to_azure_devops_while_tracker_writes_are_off() {
    let claude = working(json!({}));
    let seed = azure_seed("New", "ready-for-agent", "");
    let runs = AzureRuns::start(azure_run_scenario(&seed, &[], &claude)).await;
    let env_file = runs.fake_file(".env");
    std::fs::write(env_file, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();

    let (status, body) = runs.move_to("ready-for-human").await;
    assert_eq!(status, 409, "{body}");
    let (status, body) = runs.command("work", &run_settings()).await;
    assert_eq!(status, 200, "{body}");

    runs.until_run_is("finished").await;
    assert_eq!(runs.writes(), [json!(null); 0]);
    for prompt in runs.prompts() {
        assert!(prompt.contains("Tracker writes are switched off"));
        assert!(!prompt.contains("`gh "), "{prompt}");
    }
    for agent in runs.farm.host.calls("claude") {
        for command in [
            "az boards work-item update --id 1 --assigned-to me",
            "az repos pr create --draft true",
            "az repos pr work-item add --id 1 --work-items 1",
            "az devops invoke --area wit --resource comments --http-method POST",
        ] {
            assert!(is_denied(&agent, command), "{command}");
        }
        let reading = "az devops invoke --area wit --resource comments --org a";
        assert!(!is_denied(&agent, reading));
    }
}

#[tokio::test]
async fn a_run_start_writes_nothing_on_a_work_item_that_was_taken_while_the_worktree_was_cut() {
    let mut seen = azure_run_scenario(&azure_seed("New", "", ""), &[], &json!({}));
    let whose = format!("({IN_SPRINT}) AND [System.Id] = {SEED} AND [System.AssignedTo] = @Me");
    for call in seen["az"].as_array_mut().unwrap() {
        let query = call["stdin"]["query"].as_str().unwrap_or_default();
        if query.contains(&whose) {
            *call = then(call.clone(), "taken.json");
        }
    }
    let runs = AzureRuns::start(seen).await;
    let taken = with_rev(azure_seed("New", "", "Someone Else"), 4);
    runs.put("taken.json", &azure_run_scenario(&taken, &[], &json!({})));

    let (status, body) = runs.command("work", &run_settings()).await;

    assert_eq!(status, 409, "{body}");
    assert_eq!(runs.writes(), [json!(null); 0]);
    assert_eq!((runs.worktrees(), runs.branches()), (0, String::new()));
}

#[tokio::test]
async fn a_work_item_that_left_the_scope_gets_no_run_and_no_move() {
    let mut scenario = azure_run_scenario(&azure_seed("New", "", ""), &[], &json!({}));
    let calls = scenario["az"].as_array_mut().unwrap();
    for call in calls {
        let query = call["stdin"]["query"].as_str().unwrap_or_default();
        if query.contains(&format!("({IN_SPRINT}) AND [System.Id] = {SEED}")) {
            call["stdout"] = json!({"workItems": []}).to_string().into();
        }
    }
    let runs = AzureRuns::start(scenario).await;

    for (command, body) in [
        ("triage", run_settings()),
        ("work", run_settings()),
        ("move", json!({"action": "ready-for-agent"})),
    ] {
        let (status, answer) = runs.command(command, &body).await;
        assert_eq!(status, 409, "{command}: {answer}");
    }
    assert_eq!(runs.writes(), [json!(null); 0]);
}

#[tokio::test]
async fn a_work_item_with_a_run_stays_on_the_board_when_its_project_gets_a_new_area() {
    let claude = json!({"until": "/never"});
    let mine = azure_seed("New", "", "me");
    let claim = az_update(&["--assigned-to", "me"], &mine);
    let scenario = azure_run_scenario(&azure_seed("New", "", ""), &[claim], &claude);
    let runs = AzureRuns::start(scenario).await;
    assert_eq!(runs.command("triage", &run_settings()).await.0, 200);
    let barn = "[System.AreaPath] UNDER 'agents-farm\\Barn' \
        AND [System.IterationPath] = @CurrentIteration";
    let with_run = format!("{barn} OR [System.Id] IN ({SEED})");
    let mut scenario = azure_scenario(&mine, &[&with_run]);
    let calls = scenario["az"].as_array_mut().unwrap();
    let of_me = format!("({barn}) AND [System.AssignedTo] = @Me");
    calls.push(wiql(&format!("({barn})"), 0, 1, &[]));
    calls.push(wiql(&format!("({barn})"), 0, 5_000, &[]));
    calls.push(wiql(&of_me, 0, 5_000, &[]));
    runs.farm.host.script(&scenario);
    let clone = runs.farm.clone.path();
    git(clone, &["remote", "set-url", "origin", AZURE_ORIGIN]);

    let edit = json!({"areaPath": "agents-farm\\Barn"});
    let (status, body) = runs.farm.save(reqwest::Method::PUT, "/1", edit).await;

    assert_eq!(status, 200, "{body}");
    let poll = poll_until(&runs.farm.host, |p| p["status"] == "ok").await;
    assert_eq!(poll["workItems"][0]["number"], SEED, "{poll}");
}

#[tokio::test]
async fn a_stop_leaves_an_assignment_alone_that_was_made_while_it_read_the_work_item() {
    let claude = json!({"until": "/never"});
    let mine = azure_seed("New", "", "me");
    let claim = az_update(&["--assigned-to", "me"], &mine);
    let scenario = azure_run_scenario(&azure_seed("New", "", ""), &[claim], &claude);
    let runs = AzureRuns::start(scenario).await;
    assert_eq!(runs.command("triage", &run_settings()).await.0, 200);
    let release = [set_field("AssignedTo", "")];
    let stale = json!({"value": {"Message": "VS403351: Test Operation for path /rev"}});
    let taken = with_rev(azure_seed("New", "", "Someone Else"), 4);
    let taken = azure_run_scenario(&taken, &[az_patch(3, &release, 412, &stale)], &claude);
    runs.put("taken.json", &taken);
    let mut racing = azure_run_scenario(&mine, &[], &claude);
    let calls = racing["az"].as_array_mut().unwrap();
    let whose = calls.pop().unwrap();
    calls.push(then(whose, "taken.json"));
    runs.farm.host.script(&racing);

    let path = "/api/runs/1/stop";
    let (status, body) = send(reqwest::Method::POST, &runs.farm.host, path, &json!({})).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(runs.writes()[1..], [json!(release)]);
}

#[tokio::test]
async fn a_run_stops_while_tracker_writes_are_off_and_azure_devops_is_out_of_reach() {
    let claim = az_update(&["--assigned-to", "me"], &azure_seed("New", "", "me"));
    let claude = json!({"until": "/never"});
    let scenario = azure_run_scenario(&azure_seed("New", "", ""), &[claim], &claude);
    let runs = AzureRuns::start(scenario).await;
    assert_eq!(runs.command("triage", &run_settings()).await.0, 200);
    let env_file = runs.fake_file(".env");
    std::fs::write(env_file, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
    runs.farm.host.script(&json!({"az": [], "claude": {}}));

    let path = "/api/runs/1/stop";
    let (status, body) = send(reqwest::Method::POST, &runs.farm.host, path, &json!({})).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(runs.writes().len(), 1);
}

/// In every farm's clone. It runs the shell text in its first argument.
const SETUP_SCRIPT: &str = "scripts/set up.sh";

/// The worktree setup that runs `text`.
fn script_running(text: &str) -> Value {
    let quoted = format!("'{}'", text.replace('\'', r"'\''"));
    json!({"kind": "script", "name": SETUP_SCRIPT, "arguments": quoted})
}

/// What a setup script leaves in the worktree on each run: the port that it got.
const SETUP: &str = "echo \"port $WORKTREE_PORT\" >> setup.log";

/// Stands in for a project's own skill: the recording lists it, and no working stage invokes it.
const SETUP_SKILL: &str = "mattpocock-skills:triage";

impl TriageFarm {
    /// `held`, in a project whose setup is the skill `entry`, or a script that runs `entry`.
    async fn with_setup(kind: &str, entry: &str, stages: Value) -> TriageFarm {
        let farm = TriageFarm::held(stages).await;
        let setup = match kind {
            "script" => script_running(entry),
            _ => json!({"kind": kind, "name": entry}),
        };
        let setup = json!({"worktreeSetup": setup});
        assert_eq!(farm.save_settings(setup).await.0, 200);
        farm
    }

    async fn latest_run(&self) -> Value {
        let poll = poll_until(&self.host, |_| true).await;
        poll["runs"][TRIAGED.to_string()][0].clone()
    }

    fn worktree(&self) -> std::path::PathBuf {
        worktree_in(self.clone.path(), self.data.path(), "work", OUR_ITEM)
    }

    fn setups(&self) -> Vec<String> {
        let log = std::fs::read_to_string(self.worktree().join("setup.log"));
        log.unwrap_or_default().lines().map(String::from).collect()
    }

    /// The `count` process ids that a script writes to a file in the worktree.
    async fn pids_in(&self, file: &str, count: usize) -> Vec<Value> {
        let file = self.worktree().join(file);
        let text = || std::fs::read_to_string(&file).unwrap_or_default();
        wait_for(|| text().ends_with('\n') && text().split_whitespace().count() == count).await;
        let pid = |pid: &str| pid.parse::<i64>().unwrap().into();
        text().split_whitespace().map(pid).collect()
    }
}

#[tokio::test]
async fn a_setup_script_runs_before_verify_and_every_stage_gets_its_port() {
    let farm = TriageFarm::with_setup("script", SETUP, json!({})).await;

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("finished").await;
    let run = farm.latest_run().await;
    let port = run["port"].as_i64().unwrap();
    assert_eq!(farm.setups(), [format!("port {port}")]);
    assert_eq!(run["stages"][0], json!({"stage": "setup", "agents": [1]}));
    let agents = farm.host.calls("claude");
    assert_eq!(agents.len(), STAGES.len(), "the script has no agent");
    for agent in &agents {
        assert_eq!(agent["port"], port.to_string());
    }
    let prompts = farm.prompts();
    assert!(prompts[0].contains("You are the verify agent"));
    assert!(prompts.iter().all(|p| p.contains(&port.to_string())));
}

#[tokio::test]
async fn a_setup_script_gets_its_arguments_as_a_shell_reads_them() {
    let farm = TriageFarm::held(json!({})).await;
    let arguments = r#" 'echo "$2, $3" >> setup.log' "$WORKTREE_PORT" 'two words' "#;
    let setup = json!({"kind": "script", "name": SETUP_SCRIPT, "arguments": arguments});
    let (status, body) = farm.save_settings(json!({"worktreeSetup": setup})).await;
    assert_eq!(status, 200, "{body}");

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("finished").await;
    let port = farm.latest_run().await["port"].clone();
    assert_eq!(farm.setups(), [format!("{port}, two words")]);
}

#[tokio::test]
async fn a_run_without_a_setup_entry_starts_at_verify_and_offers_no_app() {
    let farm = TriageFarm::held(json!({})).await;

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("finished").await;
    let run = farm.latest_run().await;
    assert_eq!(run["stages"], stage_list(5));
    assert_eq!(run["port"], Value::Null);
    let port = farm.host.calls("claude")[0]["port"].clone();
    assert!(port.as_str().unwrap().parse::<u16>().unwrap() > 0);
}

#[tokio::test]
async fn a_failed_setup_script_pauses_the_run_and_retry_runs_it_again_in_its_worktree() {
    let script = format!("{SETUP}; test -f ready || {{ echo no node here >&2; exit 3; }}");
    let farm = TriageFarm::with_setup("script", &script, json!({})).await;

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("paused").await;
    let notice = farm.inbox_of(1).await.remove(0);
    assert_eq!(notice["reason"], "failed");
    assert_eq!(notice["stage"], "setup");
    assert_eq!(notice["actions"], json!(["retry", "stop"]));
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("no node here"), "{body}");
    assert!(body.contains("exit status: 3"), "{body}");
    assert!(farm.host.calls("claude").is_empty());

    std::fs::write(farm.worktree().join("ready"), "").unwrap();
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    let setups = farm.setups();
    assert_eq!(setups.len(), 2);
    assert_eq!(setups[0], setups[1], "the port stays");
}

#[tokio::test]
async fn a_paused_setup_script_ends_itself_and_is_retried_not_resumed() {
    let script = format!(
        "trap 'echo > ended; exit 1' TERM; {SETUP}; test -f ended && exit; sleep 60 & wait"
    );
    let farm = TriageFarm::with_setup("script", &script, json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    wait_for(|| farm.setups().len() == 1).await;

    assert_eq!(farm.command("pause", &json!({})).await.0, 200);

    farm.until_run_is("paused").await;
    assert!(farm.worktree().join("ended").exists());
    assert_eq!(farm.latest_run().await["interrupted"], false);
    farm.inbox_of(0).await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    assert_eq!(farm.setups().len(), 2);
}

#[tokio::test]
async fn a_setup_script_that_ignores_the_pause_is_killed_with_its_children() {
    for script in [
        "trap '' TERM; sleep 60 & echo \"$$ $!\" > pids; wait",
        // The child is born ignoring the pause, so none can come too early for it.
        "trap '' TERM; sleep 60 & trap - TERM; echo \"$$ $!\" > pids; wait",
    ] {
        let farm = TriageFarm::with_setup("script", script, json!({})).await;
        assert_eq!(farm.work().await.0, 200);
        let pids = farm.pids_in("pids", 2).await;
        assert!(pids.iter().all(is_alive));

        let asked = std::time::Instant::now();
        assert_eq!(farm.command("pause", &json!({})).await.0, 200);

        assert!(asked.elapsed() >= GRACE, "{script} got its grace period");
        farm.until_run_is("paused").await;
        wait_for(|| !pids.iter().any(is_alive)).await;
    }
}

#[tokio::test]
async fn a_setup_skill_runs_in_an_agent_whose_outcome_file_says_how_it_went() {
    let failed = json!({"status": "failed", "summary": "The registry is down."});
    let stages = json!({"setup": {"outcome": failed}});
    let farm = TriageFarm::with_setup("skill", &format!(" /{SETUP_SKILL} "), stages).await;

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("paused").await;
    let notice = farm.inbox_of(1).await.remove(0);
    assert_eq!(notice["body"], "The registry is down.");
    let port = farm.latest_run().await["port"].to_string();
    let agent = farm.host.calls("claude").remove(0);
    assert_eq!(agent["port"], port.as_str());
    let args = agent["claude"].as_array().unwrap();
    assert!(args.contains(&json!("sonnet")), "the doing group's model");
    let prompt = farm.prompts().remove(0);
    let opening = format!("/{SETUP_SKILL} Set up this worktree");
    assert!(prompt.starts_with(&opening), "{prompt}");
    assert!(prompt.contains("in the background"), "{prompt}");

    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    let prompts = farm.prompts();
    assert!(prompts[1].contains("The registry is down."));
    assert!(prompts[2].contains("You are the verify agent"));
}

#[tokio::test]
async fn a_setup_skill_that_is_not_loaded_is_named_in_the_notice() {
    let farm = TriageFarm::with_setup("skill", "prepare", json!({})).await;
    assert_eq!(farm.work().await.0, 200);

    let entry = farm.inbox_of(1).await.remove(0);

    assert_eq!(
        (&entry["reason"], &entry["stage"]),
        (&"missing skill".into(), &"setup".into())
    );
    assert!(entry["body"].as_str().unwrap().contains("`prepare`"));
    farm.until_run_is("paused").await;

    let loaded = json!({"setup": {"replay": farm.recording_with_skills(&["prepare"])}});
    farm.host.script(&TriageFarm::held_scenario(loaded));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;

    farm.inbox_of(1).await;
    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("setup", &json!({})).await.0, 200);
    let entries = farm.inbox_of(2).await;
    let failed = entries.iter().find(|e| e["reason"] == "setup failed");
    assert!(
        failed.unwrap()["body"]
            .as_str()
            .unwrap()
            .contains("`prepare`")
    );
}

#[tokio::test]
async fn a_setup_skill_paused_at_its_question_starts_from_the_beginning() {
    let replays = tempfile::tempdir().unwrap();
    let replay = replays.path().join("replay");
    let input = json!({"questions": [question("Which?", false)]});
    let ask = request("ask", "AskUserQuestion", &input);
    std::fs::write(&replay, format!("{ask}\n{{\"type\":\"result\"}}")).unwrap();
    let stages = json!({"setup": {"replay": replay, "asks": true, "stuck": true}});
    let farm = TriageFarm::with_setup("skill", "prepare", stages).await;
    assert_eq!(farm.work().await.0, 200);
    farm.inbox_of(1).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_run_is("paused").await;

    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.inbox_of(1).await;
    let calls = farm.host.calls("claude");
    assert_eq!(option_value(&calls[1], "--resume"), None);
    let prompts = farm.prompts();
    let last = prompts.last().unwrap();
    assert!(last.starts_with("/prepare "), "{last}");
}

#[tokio::test]
async fn a_worktree_entry_is_optional_a_script_is_in_the_clone_and_a_skill_is_one_word() {
    let farm = TriageFarm::held(json!({})).await;
    for entry in ["worktreeSetup", "worktreeTeardown"] {
        checks_a_worktree_entry(&farm, entry).await;
    }
}

async fn checks_a_worktree_entry(farm: &TriageFarm, entry: &str) {
    assert_eq!(projects(&farm.host).await[0][entry], Value::Null);
    for (kind, name, saved) in [
        ("script", "  ", Value::Null),
        ("skill", " / ", Value::Null),
        (
            "skill",
            "/team:setup",
            json!({"kind": "skill", "name": "team:setup", "arguments": ""}),
        ),
        (
            "script",
            " scripts/setup.sh ",
            json!({"kind": "script", "name": "scripts/setup.sh", "arguments": ""}),
        ),
    ] {
        let setting = json!({entry: {"kind": kind, "name": name}});
        let (status, body) = farm.save_settings(setting).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["project"][entry], saved);
    }
    for (kind, name) in [
        ("skill", "set up"),
        ("script", "/bin/sh"),
        ("script", "../setup.sh"),
    ] {
        let refused = json!({entry: {"kind": kind, "name": name}});
        assert_eq!(farm.save_settings(refused).await.0, 400, "{name}");
    }
}

impl TriageFarm {
    /// Set up, with one commit in its worktree, and stopped by the dev at Implement.
    async fn stopped() -> TriageFarm {
        let stages = json!({"implement": {"until": "/never"}});
        let farm = TriageFarm::with_setup("script", SETUP, stages).await;
        assert_eq!(farm.work().await.0, 200);
        farm.until_agent_spoke(3).await;
        let commit = ["commit", "-q", "--allow-empty", "-m", "half done"];
        git(&farm.worktree(), &commit);
        assert_eq!(farm.command("stop", &json!({})).await.0, 200);
        farm.until_run_is("stopped").await;
        farm.host.script(&TriageFarm::held_scenario(json!({})));
        farm
    }

    async fn work_again(&self) -> Value {
        let (status, body) = self.work().await;
        assert_eq!(status, 200, "{body}");
        self.until_run_is("finished").await;
        self.latest_run().await
    }

    fn head(&self) -> String {
        git(&self.worktree(), &["log", "-1", "--format=%s %D"])
    }
}

#[tokio::test]
async fn a_run_after_a_stop_goes_back_into_the_kept_worktree_with_its_port_and_setup() {
    let farm = TriageFarm::stopped().await;
    let port = farm.latest_run().await["port"].clone();
    std::fs::write(farm.worktree().join("unsaved.txt"), "half").unwrap();
    let changed = json!({
        "branchNameTemplate": "other/{id}",
        "worktreeSetup": script_running("echo changed >> setup.log"),
    });
    assert_eq!(farm.save_settings(changed).await.0, 200);

    let run = farm.work_again().await;

    assert_eq!(run["port"], port);
    assert_eq!(run["stages"][0]["stage"], "verify");
    assert_eq!(farm.setups(), [format!("port {port}")]);
    assert_eq!(farm.head(), format!("half done HEAD -> {BRANCH}"));
    assert!(farm.worktree().join("unsaved.txt").exists());
    let prompts = farm.prompts();
    assert!(!prompts[0].contains("earlier run"), "{}", prompts[0]);
    assert!(prompts[2].contains("earlier run"), "{}", prompts[2]);
    let draft_pr = &prompts[5];
    assert!(draft_pr.contains("already has an open pull request, use that one"));
}

/// Named as the git that the factory on `data` starts for the worktree, and waits for good.
fn git_worktree_of(data: &Path, command: &str, worktree: &Path) -> Child {
    use std::os::unix::process::CommandExt;
    Command::new("sh")
        .arg0("git")
        .args(["-c", "while :; do sleep 1; done", "worktree", command])
        .arg(worktree)
        .stdin(std::fs::File::open(data).unwrap())
        .spawn()
        .unwrap()
}

#[tokio::test]
async fn a_run_start_leaves_the_git_of_another_factory_in_its_worktree_alive_and_is_refused() {
    let other = tempfile::tempdir().unwrap();
    let works = TriageFarm::stopped().await;
    let kept = works.worktree();
    let triages = TriageFarm::claimed(json!({"result": done()})).await;
    let old = worktree_in(
        triages.clone.path(),
        triages.data.path(),
        "triage",
        OUR_ITEM,
    );
    std::fs::create_dir_all(&old).unwrap();
    let never_worked = TriageFarm::held(json!({})).await;
    let theirs_alone = never_worked.worktree();
    std::fs::create_dir_all(&theirs_alone).unwrap();
    for (farm, start, command, worktree, once_it_ended) in [
        (&works, "work", "remove", kept, 200),
        (&triages, "triage", "add", old, 200),
        (&never_worked, "work", "add", theirs_alone, 409),
    ] {
        let mut theirs = git_worktree_of(other.path(), command, &worktree);
        let _ends_with_the_test = Sleepers(vec![theirs.id().into()]);

        let (status, body) = farm.start_run(start, &run_settings()).await;

        assert!(theirs.try_wait().unwrap().is_none(), "{start}");
        assert_ne!(status, 200, "{body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains("another factory"), "{error}");
        assert!(error.contains(worktree.to_str().unwrap()), "{error}");
        assert!(worktree.exists());

        theirs.kill().unwrap();
        theirs.wait().unwrap();
        let (status, body) = farm.start_run(start, &run_settings()).await;
        assert_eq!(status, once_it_ended, "{body}");
    }
}

#[tokio::test]
async fn a_run_goes_into_a_kept_worktree_only_once_no_git_of_a_cut_off_teardown_removes_it() {
    let farm = TriageFarm::stopped().await;
    let mut leftover = git_worktree_of(farm.data.path(), "remove", &farm.worktree());
    let _ends_with_the_test = Sleepers(vec![leftover.id().into()]);
    farm.host.replace("ps", "#!/bin/sh\nexit 1\n");

    let (status, body) = farm.work().await;

    assert_eq!(status, 409, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("may still delete"), "{error}");
    assert!(leftover.try_wait().unwrap().is_none());

    // As on a loaded machine: the look takes longer than the grace time.
    let slow = "case \"$*\" in *-ww*) sleep 1.5;; esac";
    let script = format!("#!/bin/sh\nPATH=${{PATH#*:}}\n{slow}\nexec ps \"$@\"\n");
    farm.host.replace("ps", &script);
    farm.work_again().await;

    assert!(!leftover.wait().unwrap().success());
    assert_eq!(farm.head(), format!("half done HEAD -> {BRANCH}"));
}

#[tokio::test]
async fn a_worktree_deleted_by_hand_is_cut_again_on_the_branch_that_is_left() {
    let farm = TriageFarm::stopped().await;
    let delete = || std::fs::remove_dir_all(farm.worktree()).unwrap();
    let on_branch = format!("half done HEAD -> {BRANCH}");

    delete();
    let run = farm.work_again().await;
    assert_eq!(run["stages"][0]["stage"], "setup");
    assert_eq!(farm.setups().len(), 1);
    assert_eq!(farm.head(), on_branch, "the local branch");

    git(&farm.worktree(), &["push", "-q", "origin", BRANCH]);
    delete();
    git(farm.clone.path(), &["worktree", "prune"]);
    git(farm.clone.path(), &["branch", "-D", BRANCH]);
    farm.work_again().await;
    assert!(farm.head().starts_with(&on_branch), "the remote branch");

    git(
        &farm.worktree(),
        &["push", "-q", "origin", "--delete", BRANCH],
    );
    delete();
    git(farm.clone.path(), &["worktree", "prune"]);
    git(farm.clone.path(), &["branch", "-D", BRANCH]);
    farm.work_again().await;
    assert!(farm.head().starts_with("first HEAD -> "), "{}", farm.head());
}

#[tokio::test]
async fn a_clone_path_through_a_symlink_takes_a_worktree_deleted_with_its_folder() {
    let farm = TriageFarm::stopped().await;
    let link = farm.fake_file("clone");
    std::os::unix::fs::symlink(farm.clone.path(), &link).unwrap();
    std::fs::remove_dir_all(farm.clone.path().join(".claude/worktrees")).unwrap();
    let (status, body) = farm.save_settings(json!({"clonePath": link})).await;
    assert_eq!(status, 200, "{body}");

    farm.work_again().await;

    assert_eq!(farm.head(), format!("half done HEAD -> {BRANCH}"));
}

#[tokio::test]
async fn a_folder_that_is_no_worktree_of_an_earlier_run_is_refused_and_left_alone() {
    let farm = TriageFarm::stopped().await;
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    std::fs::create_dir(farm.worktree()).unwrap();
    std::fs::write(farm.worktree().join("app.log"), "still here").unwrap();
    let unknown = TriageFarm::held(json!({})).await;
    let add = ["worktree", "add", "-q", "-b", "other"];
    let path = unknown.worktree();
    git(
        unknown.clone.path(),
        &[&add[..], &[path.to_str().unwrap()]].concat(),
    );

    for farm in [&farm, &unknown] {
        let (status, body) = farm.work().await;

        assert_eq!(status, 409, "{body}");
        let folder = farm.worktree();
        let error = body["error"].as_str().unwrap();
        assert!(error.contains(folder.to_str().unwrap()), "{error}");
        assert!(folder.exists());
    }
    assert!(farm.worktree().join("app.log").exists());
}

#[tokio::test]
async fn retry_stage_without_the_worktree_folder_names_the_folder() {
    let failed = json!({"verify": {"outcome": {"status": "failed", "summary": "No."}}});
    for farm in [
        TriageFarm::held(failed).await,
        TriageFarm::with_setup("script", "exit 1", json!({})).await,
    ] {
        assert_eq!(farm.work().await.0, 200);
        farm.until_run_is("paused").await;
        let first = farm.inbox_of(1).await[0]["id"].clone();
        let folder = farm.worktree();
        std::fs::remove_dir_all(&folder).unwrap();

        assert_eq!(farm.command("retry", &json!({})).await.0, 200);

        let raised = |s: &Value| s["inbox"][0]["id"].is_i64() && s["inbox"][0]["id"] != first;
        let snapshot = snapshot_until(&farm.host, raised).await;
        let body = snapshot["inbox"][0]["body"].as_str().unwrap();
        assert!(
            body.contains("worktree folder of this run is gone"),
            "{body}"
        );
        assert!(body.contains(folder.to_str().unwrap()), "{body}");
    }
}

#[tokio::test]
async fn no_agent_starts_in_a_plain_folder_where_git_would_find_the_clone() {
    let failed = json!({"verify": {"outcome": {"status": "failed", "summary": "No."}}});
    let farm = TriageFarm::held(failed).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("paused").await;
    let first = farm.inbox_of(1).await[0]["id"].clone();
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    std::fs::create_dir(farm.worktree()).unwrap();

    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    let raised = |s: &Value| s["inbox"][0]["id"].is_i64() && s["inbox"][0]["id"] != first;
    snapshot_until(&farm.host, raised).await;
    assert_eq!(farm.host.calls("claude").len(), 1);
}

#[tokio::test]
async fn git_refuses_a_branch_that_another_worktree_has_checked_out() {
    let farm = TriageFarm::stopped().await;
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    git(farm.clone.path(), &["worktree", "prune"]);
    git(farm.clone.path(), &["checkout", "-q", BRANCH]);

    let (status, body) = farm.work().await;

    assert_eq!(status, 502, "{body}");
    let error = body["error"].as_str().unwrap();
    let clone = farm.clone.path().file_name().unwrap().to_str().unwrap();
    assert!(
        error.contains(clone),
        "it names the other checkout: {error}"
    );
    assert_eq!(farm.worktrees(), 0);
    assert!(farm.has_branch(BRANCH));
}

#[tokio::test]
async fn a_setup_that_never_finished_runs_in_the_next_run_as_the_project_has_it_then() {
    let farm = TriageFarm::with_setup("script", "exit 1", json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("paused").await;
    let port = farm.latest_run().await["port"].clone();
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    let fixed = json!({"worktreeSetup": script_running(SETUP)});
    assert_eq!(farm.save_settings(fixed).await.0, 200);

    let run = farm.work_again().await;

    assert_eq!(run["port"], port);
    assert_eq!(farm.setups(), [format!("port {port}")]);
}

#[tokio::test]
async fn a_failed_start_of_a_later_run_leaves_the_kept_worktree_alone() {
    let farm = TriageFarm::stopped().await;
    let unassigned = facts(&["ready-for-agent"], &[]);
    farm.host
        .script(&triage_scenario(unassigned, &[], working(json!({}))));

    assert_eq!(farm.work().await.0, 502);

    assert_eq!(farm.head(), format!("half done HEAD -> {BRANCH}"));
}

impl TriageFarm {
    async fn until_run_is_at(&self, state: &str, stage: &str) -> Value {
        let at = |run: &Value| run["state"] == state && run["stage"] == stage;
        let poll = poll_until(&self.host, |p| at(&p["runs"][TRIAGED.to_string()][0])).await;
        poll["runs"][TRIAGED.to_string()][0].clone()
    }
}

#[tokio::test]
async fn a_setup_skill_leaves_the_feedback_to_the_next_agent_of_the_run() {
    let stages = json!({"implement": {"until": "/never"}});
    let farm = TriageFarm::with_setup("skill", SETUP_SKILL, stages).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(3).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_run_is("paused").await;
    assert_eq!(farm.feedback("Use S3.", false).await.0, 200);
    let mut scenario = TriageFarm::held_scenario(json!({}));
    scenario["claude"]["outcome"] = json!({"status": "done", "summary": "Resumed and built."});
    farm.host.script(&scenario);

    assert_eq!(farm.command("setup", &json!({})).await.0, 200);
    farm.until_run_is_at("paused", "implement").await;
    farm.until_unread(&["Use S3."]).await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;

    let prompts = farm.prompts();
    assert!(
        prompts[3].contains("Set up this worktree"),
        "{}",
        prompts[3]
    );
    assert!(!prompts[3].contains("Use S3."), "{}", prompts[3]);
    assert!(prompts[4].contains("Use S3."), "{}", prompts[4]);
}

/// Stands in for the project's own, as `SETUP_SKILL` does.
const BROWSER_SKILL: &str = SETUP_SKILL;

impl TriageFarm {
    async fn work_with_browser_checks(&self, project: Value, reviewers: u64) {
        assert_eq!(self.save_settings(project).await.0, 200);
        let mut settings = run_settings();
        settings["reviewerCount"] = reviewers.into();
        settings["browserChecks"] = true.into();
        let (status, body) = self.start_run("work", &settings).await;
        assert_eq!(status, 200, "{body}");
    }

    async fn reached(&self) -> Vec<String> {
        let run = self.latest_run().await;
        let stages = run["stages"].as_array().unwrap().iter();
        stages
            .map(|s| s["stage"].as_str().unwrap().into())
            .collect()
    }
}

#[tokio::test]
async fn browser_checks_come_after_implement_and_on_the_final_code() {
    let to_fix = found(json!([scored("At 80", 80, "confirmed")]));
    for (reviewers, judge, between) in [
        (0, found(json!([])), vec![]),
        (1, found(json!([])), vec!["review", "judge"]),
        (1, to_fix, vec!["review", "judge", "fix"]),
    ] {
        let farm = TriageFarm::held(json!({})).await;
        let begin = farm.fake_file("begin");
        let stages = json!({"verify": {"until": begin}, "judge": judge});
        farm.host.script(&TriageFarm::held_scenario(stages));

        let skill = json!({"browserSkill": BROWSER_SKILL});
        farm.work_with_browser_checks(skill, reviewers).await;
        assert_eq!(farm.save_settings(json!({})).await.0, 200);
        std::fs::write(&begin, "").unwrap();

        farm.until_run_is("finished").await;
        let before = ["verify", "implement", "browser-check", "simplify"];
        let after = ["final-browser-check", "draft-pr", "summary"];
        let expected = [&before[..], &between, &after].concat();
        assert_eq!(farm.reached().await, expected);
        assert_eq!(farm.latest_run().await["browserChecks"], true);

        for stage in ["browser-check", "final-browser-check"] {
            let place = expected.iter().position(|s| *s == stage).unwrap();
            let call = &farm.host.calls("claude")[place];
            assert_eq!(option_value(call, "--model"), Some("sonnet"));
            let prompt = farm.prompts_of(stage).remove(0);
            assert!(
                prompt.starts_with(&format!("/{BROWSER_SKILL} ")),
                "{prompt}"
            );
            let named = format!("the port {} to itself", call["port"].as_str().unwrap());
            assert!(prompt.contains(&named), "{prompt}");
        }
        let summary = farm.prompts_of("summary").remove(0);
        let last = "The pane opens: final-browser-check saw it.";
        assert!(summary.contains(last), "{summary}");
        assert!(!summary.contains(": browser-check saw it."), "{summary}");
    }
}

#[tokio::test]
async fn a_browser_check_goes_on_only_when_every_criterion_holds() {
    let holds = criterion("It opens", true, "It opened.");
    let fails = criterion("It\n\ncloses", false, "Escape does\nnothing.");
    let unreadable = json!({"criterion": "It closes", "passed": "no"});
    let unchecked = json!({"criterion": "It closes", "passed": null});
    let still_fails = "- It closes: Escape does nothing.";
    for (stage, status, criteria, reason, body) in [
        (
            "browser-check",
            "done",
            json!([]),
            "failed",
            "no result of any acceptance criterion",
        ),
        (
            "browser-check",
            "done",
            json!([holds, fails]),
            "blocked",
            still_fails,
        ),
        (
            "final-browser-check",
            "done",
            json!([fails]),
            "blocked",
            still_fails,
        ),
        (
            "browser-check",
            "blocked",
            json!([fails]),
            "blocked",
            still_fails,
        ),
        (
            "browser-check",
            "failed",
            json!([fails]),
            "blocked",
            still_fails,
        ),
        (
            "browser-check",
            "done",
            json!([holds, unreadable]),
            "failed",
            "is not valid",
        ),
        (
            "browser-check",
            "blocked",
            json!([unchecked]),
            "blocked",
            "What the check found.",
        ),
    ] {
        let outcome = browser_outcome(status, criteria);
        let farm = TriageFarm::held(json!({stage: outcome})).await;
        let skill = json!({"browserSkill": BROWSER_SKILL});
        farm.work_with_browser_checks(skill, 0).await;

        let notice = farm.inbox_of(1).await.remove(0);
        assert_eq!(
            (&notice["stage"], &notice["reason"]),
            (&json!(stage), &json!(reason)),
            "{notice}"
        );
        assert_eq!(notice["actions"], json!(["retry", "stop"]));
        assert!(notice["body"].as_str().unwrap().contains(body), "{notice}");
        farm.until_run_is_at("paused", stage).await;

        farm.host.script(&TriageFarm::held_scenario(json!({})));
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);
        farm.until_run_is("finished").await;
        let retried = farm.prompts_of(stage).remove(1);
        assert!(retried.contains(body), "{retried}");
    }
}

#[tokio::test]
async fn a_browser_check_waits_for_the_app_of_the_setup_and_spends_nothing_without_it() {
    let farm = TriageFarm::held(json!({})).await;
    let settings = json!({"browserSkill": BROWSER_SKILL, "worktreeSetup": script_running(SETUP)});
    farm.work_with_browser_checks(settings, 0).await;

    let notice = farm.inbox_of(1).await.remove(0);
    assert_eq!(
        (&notice["stage"], &notice["reason"]),
        (&json!("browser-check"), &json!("blocked"))
    );
    let port = farm.latest_run().await["port"].as_u64().unwrap();
    let body = notice["body"].as_str().unwrap();
    assert!(
        body.contains(&format!("Nothing answers on port {port}")),
        "{body}"
    );
    farm.until_run_is_at("paused", "browser-check").await;
    let spawned = farm.host.calls("claude").len();
    assert_eq!(spawned, 2, "only Verify and Implement had an agent");

    assert_eq!(farm.command("setup", &json!({})).await.0, 200);
    wait_for(|| farm.setups().len() == 2).await;
    farm.until_run_is_at("paused", "browser-check").await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    let run = farm.until_run_is_at("paused", "browser-check").await;
    assert_eq!(run["interrupted"], true, "the pause ended the wait");
    assert_eq!(farm.host.calls("claude").len(), spawned);

    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    // Shorter than the grace period, and long enough for a first try that finds nothing.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let _app = std::net::TcpListener::bind(("127.0.0.1", port as u16)).unwrap();

    farm.until_run_is("finished").await;
    assert_eq!(farm.prompts_of("browser-check").len(), 1);
    assert_eq!(farm.prompts_of("final-browser-check").len(), 1);
}

/// The run at its first browser check, and the app that its setup would have started.
async fn checked_app(browser_check: Value) -> (TriageFarm, std::net::TcpListener) {
    let farm = TriageFarm::held(json!({})).await;
    let begin = farm.fake_file("begin");
    let stages = json!({"implement": {"until": begin}, "browser-check": browser_check});
    farm.host.script(&TriageFarm::held_scenario(stages));
    let settings = json!({"browserSkill": BROWSER_SKILL, "worktreeSetup": script_running(SETUP)});
    farm.work_with_browser_checks(settings, 0).await;
    let run = farm.until_run_is_at("running", "implement").await;
    let port = run["port"].as_u64().unwrap() as u16;
    let app = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    std::fs::write(&begin, "").unwrap();
    (farm, app)
}

#[tokio::test]
async fn a_browser_check_goes_on_in_its_session_after_a_resume_that_found_no_app() {
    let (farm, app) = checked_app(json!({"until": "/never"})).await;
    farm.until_agent_spoke(4).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_run_is_at("paused", "browser-check").await;
    let port = app.local_addr().unwrap();
    drop(app);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is_at("paused", "browser-check").await;
    assert_eq!(farm.host.calls("claude").len(), 3);

    let _app = std::net::TcpListener::bind(port).unwrap();
    let mut scenario = TriageFarm::held_scenario(json!({}));
    let seen = json!([criterion("It opens", true, "It opened.")]);
    // The prompt of a resumed agent names no stage.
    scenario["claude"]["outcome"] = browser_outcome("done", seen)["outcome"].take();
    farm.host.script(&scenario);
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    let calls = farm.host.calls("claude");
    let session = option_value(&calls[2], "--session-id");
    assert!(session.is_some());
    assert_eq!(option_value(&calls[3], "--resume"), session);
}

#[tokio::test]
async fn a_retry_that_found_no_app_keeps_the_devs_note_and_what_failed_for_the_next() {
    let fails = json!([criterion("It closes", false, "Escape does nothing.")]);
    let (farm, app) = checked_app(browser_outcome("done", fails)).await;
    farm.until_run_is_at("paused", "browser-check").await;
    let port = app.local_addr().unwrap();
    drop(app);
    let note = json!({"note": "The keys are in Pane.tsx."});
    assert_eq!(farm.command("retry", &note).await.0, 200);
    farm.until_run_is_at("paused", "browser-check").await;

    let _app = std::net::TcpListener::bind(port).unwrap();
    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    let prompt = farm.prompts_of("browser-check").remove(1);
    assert!(prompt.contains("Escape does nothing."), "{prompt}");
    assert!(prompt.contains("The keys are in Pane.tsx."), "{prompt}");
}

#[tokio::test]
async fn a_browser_skill_that_is_not_loaded_pauses_each_check_by_name() {
    for stage in ["browser-check", "final-browser-check"] {
        let farm = TriageFarm::held(json!({})).await;
        let loaded = json!({"replay": farm.recording_with_skills(&["sign-in"])});
        let mut stages = json!({"browser-check": loaded, "final-browser-check": loaded});
        let healthy = TriageFarm::held_scenario(stages.clone());
        stages[stage] = json!({});
        farm.host.script(&TriageFarm::held_scenario(stages));
        let skill = json!({"browserSkill": "sign-in"});
        farm.work_with_browser_checks(skill, 0).await;

        let notice = farm.inbox_of(1).await.remove(0);
        assert_eq!(
            (&notice["stage"], &notice["reason"]),
            (&json!(stage), &json!("missing skill"))
        );
        assert!(notice["body"].as_str().unwrap().contains("`sign-in`"));
        farm.until_run_is_at("paused", stage).await;

        farm.host.script(&healthy);
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);
        farm.until_run_is("finished").await;
    }
}

#[tokio::test]
async fn a_waiting_run_with_browser_checks_does_not_start_once_the_browser_skill_is_gone() {
    let farm = TriageFarm::full().await;
    let skill = json!({"browserSkill": BROWSER_SKILL});
    farm.work_with_browser_checks(skill, 0).await;
    assert_eq!(farm.save_settings(json!({})).await.0, 200);

    farm.stop_run(1).await;

    farm.until_not_started("browser skill").await;
}

#[tokio::test]
async fn only_a_browser_check_reports_criteria() {
    let mut outcome = browser_outcome("done", json!(["A note of its own."]));
    outcome["outcome"]["summary"] = "Built it.".into();
    let farm = TriageFarm::held(json!({"implement": outcome})).await;

    assert_eq!(farm.work().await.0, 200);

    farm.until_run_is("finished").await;
    assert!(farm.prompts_of("simplify")[0].contains("Built it."));
}

/// Stands in for a recording. The host never looks inside one.
const CLIP: &[u8] = b"0123456789";
/// Of a run without reviewers.
const FINAL_CHECK: i64 = 5;

fn clipped(clip: &Value) -> Value {
    let mut check = browser_outcome("done", json!([criterion("The pane opens", true, "Seen.")]));
    check["outcome"]["clip"] = clip.clone();
    check
}

/// The final browser check names `walk.webm`, unless `stages` says otherwise.
fn clip_scenario(stages: Value) -> Value {
    let mut all = json!({"final-browser-check": clipped(&"walk.webm".into())});
    let stages = stages.as_object().unwrap().clone();
    all.as_object_mut().unwrap().extend(stages);
    TriageFarm::held_scenario(all)
}

impl TriageFarm {
    fn put_run_file(&self, name: &str) {
        std::fs::create_dir_all(self.run_file("")).unwrap();
        std::fs::write(self.run_file(name), CLIP).unwrap();
    }

    async fn with_a_clip(stages: Value) -> TriageFarm {
        let farm = TriageFarm::held(json!({})).await;
        farm.put_run_file("walk.webm");
        farm.host.script(&clip_scenario(stages));
        farm
    }

    async fn check_in_the_browser(&self) {
        let skill = json!({"browserSkill": BROWSER_SKILL});
        self.work_with_browser_checks(skill, 0).await;
    }

    async fn clip(&self, agent: i64, range: Option<&str>) -> reqwest::Response {
        let url = format!("{}/api/agents/{agent}/clip", self.host.base);
        let mut request = reqwest::Client::new().get(url);
        if let Some(range) = range {
            request = request.header("range", range);
        }
        request.send().await.unwrap()
    }
}

#[tokio::test]
async fn the_clip_of_the_final_browser_check_plays_from_any_point() {
    let farm = TriageFarm::with_a_clip(json!({})).await;

    farm.check_in_the_browser().await;

    farm.until_run_is("finished").await;
    let whole = farm.clip(FINAL_CHECK, None).await;
    assert_eq!(whole.status(), 200);
    assert_eq!(whole.headers()["content-type"], "video/webm");
    assert_eq!(whole.headers()["accept-ranges"], "bytes");
    assert_eq!(whole.headers()["x-content-type-options"], "nosniff");
    assert_eq!(whole.bytes().await.unwrap(), CLIP);
    let part = farm.clip(FINAL_CHECK, Some("bytes=3-5")).await;
    assert_eq!(part.status(), 206);
    assert_eq!(part.headers()["content-range"], "bytes 3-5/10");
    assert_eq!(part.bytes().await.unwrap(), &CLIP[3..=5]);
    assert_eq!(
        farm.clip(FINAL_CHECK, Some("bytes=20-")).await.status(),
        416
    );
    for agent in [FINAL_CHECK - 1, 99] {
        assert_eq!(farm.clip(agent, None).await.status(), 404);
    }

    let path = format!("/api/agents/{FINAL_CHECK}/transcript");
    let events = farm.get(&path).await["events"].clone();
    let last = events.as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["event"]["outcome"]["clip"], "walk.webm");

    let place = farm.run_file("").canonicalize().unwrap();
    let place = format!("`{}/agent-{FINAL_CHECK}.report.webm`", place.display());
    assert!(farm.prompts_of("final-browser-check")[0].contains(&place));
    assert!(!farm.prompts_of("browser-check")[0].contains("clip"));
    assert_eq!(farm.tear_down().await.0, 200);
    wait_for(|| !farm.worktree().exists()).await;
    assert_eq!(farm.clip(FINAL_CHECK, None).await.status(), 200);
}

#[tokio::test]
async fn a_final_check_without_a_usable_clip_is_done_and_says_why_in_a_notice() {
    let elsewhere = tempfile::tempdir().unwrap();
    let outside = elsewhere.path().join("walk.webm");
    std::fs::write(&outside, CLIP).unwrap();
    for (named, why) in [
        (json!(outside), "is outside the run's folder"),
        (json!("gone.webm"), "cannot find"),
        (Value::Null, "named no clip"),
        (json!({"path": "walk.webm"}), "named no clip"),
    ] {
        let check = json!({"final-browser-check": clipped(&named)});
        let farm = TriageFarm::with_a_clip(check).await;

        farm.check_in_the_browser().await;

        farm.until_run_is("finished").await;
        assert_eq!(farm.clip(FINAL_CHECK, None).await.status(), 404);
        assert_eq!(farm.host.calls("gh"), [Value::Null; 0], "{named}");
        let notices = farm.inbox_of(2).await;
        assert_eq!(notices[0]["reason"], "clip failed");
        assert_eq!(notices[0]["workItem"], TRIAGED);
        assert_eq!(notices[0]["actions"], json!(["dismiss"]));
        let body = notices[0]["body"].as_str().unwrap();
        assert!(body.contains(why), "{body}");
        assert!(body.contains("What the check found."), "{body}");
        let path = format!("/api/inbox/{}/dismiss", notices[0]["id"]);
        let dismissed = send(reqwest::Method::POST, &farm.host, &path, &json!({})).await;
        assert_eq!(dismissed.0, 200);
        assert_eq!(farm.inbox_of(1).await[0]["reason"], "run finished");
    }
}

const CLIP_TEXT: &str = "The final browser check of this branch, recorded by the factory.";

impl TriageFarm {
    /// The `gh` call that posts `walk.webm`. `answer` has the fields of how it ends.
    fn clip_comment(&self, answer: &Value) -> Value {
        let clip = self.run_file("walk.webm").canonicalize().unwrap();
        let mut call = json!({"args": ["pr", "comment", "7", "--repo", "kurokeita/agents_farm",
            "--body", CLIP_TEXT, "--attach", clip]});
        let answer = answer.as_object().unwrap().clone();
        call.as_object_mut().unwrap().extend(answer);
        call
    }

    async fn posting(stages: Value, answer: &Value) -> TriageFarm {
        TriageFarm::posting_to("kurokeita/agents_farm", stages, answer).await
    }

    /// `now` is the present name of the origin's repository on GitHub.
    async fn posting_to(now: &str, stages: Value, answer: &Value) -> TriageFarm {
        let farm = TriageFarm::with_a_clip(json!({})).await;
        let mut scenario = clip_scenario(stages);
        let gh = scenario["gh"].as_array_mut().unwrap();
        let mut comment = farm.clip_comment(answer);
        comment["args"][4] = now.into();
        gh.push(comment);
        gh.push(json!({"stdout": format!("https://github.com/{now}\n"),
            "args": ["repo", "view", "kurokeita/agents_farm", "--json", "url", "--jq", ".url"]}));
        farm.host.script(&scenario);
        farm.check_in_the_browser().await;
        farm
    }
}

#[tokio::test]
async fn the_clip_goes_on_the_pull_request_once_whatever_happens_to_the_summary() {
    let broken = json!({"outcome": {"status": "failed", "summary": "It broke."}});
    let farm = TriageFarm::posting(json!({"summary": broken}), &json!({})).await;
    farm.until_run_is("paused").await;
    let comment = json!({"gh": farm.clip_comment(&json!({}))["args"]});
    wait_for(|| farm.host.calls("gh").len() == 1).await;
    assert_eq!(farm.host.calls("gh"), std::slice::from_ref(&comment));

    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    assert_eq!(farm.host.calls("gh"), [comment]);
    assert_eq!(farm.inbox_of(1).await[0]["reason"], "run finished");
}

async fn clip_notice(host: &Host) -> String {
    let is_it = |entry: &&Value| entry["reason"] == "clip failed";
    let find = |s: &Value| s["inbox"].as_array().unwrap().iter().find(is_it).cloned();
    let snapshot = snapshot_until(host, |s| find(s).is_some()).await;
    find(&snapshot).unwrap()["body"].as_str().unwrap().into()
}

const MAY_BE_THERE: &str =
    "The clip may not be on the pull request. Look there before you add it by hand:";

#[tokio::test]
async fn a_failed_clip_raises_a_notice_with_the_trackers_error_and_the_run_goes_on() {
    let refused = json!({"stderr": "no comment was posted: file too large", "exit": 1});
    let farm = TriageFarm::posting(json!({}), &refused).await;

    farm.until_run_is("finished").await;

    let body = clip_notice(&farm.host).await;
    let error = "no comment was posted: file too large";
    assert_eq!(body, format!("{MAY_BE_THERE} {error}"));
    assert_eq!(farm.host.calls("gh").len(), 1);
}

#[tokio::test]
async fn the_clip_goes_on_no_pull_request_of_another_repository() {
    for link in [
        "https://github.com/acme/widgets/pull/7",
        "https://github.com/kurokeita/agents_farm/pull/7 --repo acme/widgets",
    ] {
        let done = json!({"status": "done", "summary": "Opened.", "pullRequest": link});
        let farm = TriageFarm::posting(json!({"draft-pr": {"outcome": done}}), &json!({})).await;

        farm.until_run_is("finished").await;

        let body = clip_notice(&farm.host).await;
        let expected = format!("The clip is not on the pull request: `{link}` is not a pull");
        assert!(body.starts_with(&expected), "{body}");
        assert_eq!(farm.host.calls("gh"), [Value::Null; 0]);
    }
}

#[tokio::test]
async fn the_clip_follows_a_repository_that_was_renamed_on_github() {
    let link = "https://github.com/acme/renamed/pull/7";
    let done = json!({"status": "done", "summary": "Opened.", "pullRequest": link});
    let stages = json!({"draft-pr": {"outcome": done}});

    let farm = TriageFarm::posting_to("acme/renamed", stages, &json!({})).await;

    farm.until_run_is("finished").await;
    wait_for(|| farm.host.calls("gh").len() == 1).await;
    assert_eq!(farm.host.calls("gh")[0]["gh"][4], "acme/renamed");
    assert_eq!(farm.inbox_of(1).await[0]["reason"], "run finished");
}

#[tokio::test]
async fn with_tracker_writes_off_the_skipped_clip_is_logged() {
    let farm = TriageFarm::with_a_clip(json!({})).await;
    std::fs::write(farm.fake_file(".env"), "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();

    farm.check_in_the_browser().await;

    farm.until_run_is("finished").await;
    assert_eq!(farm.host.calls("gh"), [Value::Null; 0]);
    assert_eq!(farm.inbox_of(1).await[0]["reason"], "run finished");
    let skipped = "tracker writes are off, skipped: the post of the clip of run 1";
    assert!(farm.host.errors.lock().unwrap().contains(skipped));
}

#[tokio::test]
async fn a_slow_upload_holds_nothing_up_and_a_restart_in_it_does_not_post_again() {
    let farm = TriageFarm::posting(json!({}), &json!({"until": "/never"})).await;
    farm.until_run_is("finished").await;
    wait_for(|| farm.host.calls("gh").len() == 1).await;
    assert_eq!(farm.inbox_of(1).await[0]["reason"], "run finished");

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    let body = clip_notice(&farm.host).await;
    assert!(body.contains("ended while it posted the clip"), "{body}");
    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
    farm.inbox_of(2).await;
    assert_eq!(farm.host.calls("gh"), [Value::Null; 0]);
}

#[tokio::test]
async fn a_draft_pr_that_got_done_while_the_factory_was_down_still_gets_its_clip_once() {
    let farm = TriageFarm::posting(json!({"draft-pr": {"stuck": true}}), &json!({})).await;
    let agent = FINAL_CHECK + 1;
    farm.until_agent_spoke(agent).await;
    let report = json!({"status": "done", "summary": "Opened.", "pullRequest": PULL_REQUEST});
    let file = farm.run_file(&format!("agent-{agent}.report.json"));
    std::fs::write(file, report.to_string()).unwrap();
    let mut scenario = clip_scenario(json!({}));
    let comment = farm.clip_comment(&json!({}));
    scenario["gh"].as_array_mut().unwrap().push(comment.clone());

    let farm = farm.restarted(scenario.clone());

    farm.restart_notice("summary", "continue").await;
    wait_for(|| farm.host.calls("gh").len() == 1).await;
    assert_eq!(farm.host.calls("gh")[0]["gh"], comment["args"]);
    let posted = "SELECT clip = 'posted' FROM runs";
    let db = farm.db();
    wait_for(|| db.query_row(posted, [], |r| r.get(0)).unwrap()).await;
    let farm = farm.restarted(scenario);
    assert_eq!(farm.command("continue", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    assert_eq!(farm.host.calls("gh"), [Value::Null; 0]);
}

#[tokio::test]
async fn the_clips_of_a_work_item_go_with_its_transcripts() {
    let farm = TriageFarm::posting(json!({}), &json!({})).await;
    farm.until_run_is("finished").await;
    std::fs::create_dir(farm.run_file("raw")).unwrap();
    farm.put_run_file("raw/first take.mp4");
    let logs = |agents: std::ops::RangeInclusive<i64>| -> u64 {
        let log = |agent| std::fs::metadata(farm.run_file(&format!("agent-{agent}.jsonl")));
        agents.map(|agent| log(agent).unwrap().len()).sum()
    };
    let bytes = logs(1..=7) + 2 * CLIP.len() as u64;
    let size = json!({"runs": 1, "bytes": bytes});
    let of_the_work_item = format!("/api/projects/1/work-items/{TRIAGED}/transcripts");
    assert_eq!(farm.get(&of_the_work_item).await, size);
    assert_eq!(farm.get("/api/projects/1/transcripts").await, size);

    assert_eq!(farm.delete_transcripts().await.0, 200);

    assert!(!farm.run_file("walk.webm").exists());
    assert!(!farm.run_file("raw/first take.mp4").exists());
    assert!(farm.run_file("agent-5.outcome.json").exists());
    assert_eq!(farm.clip(FINAL_CHECK, None).await.status(), 404);
    let nothing = json!({"runs": 0, "bytes": 0});
    assert_eq!(farm.get(&of_the_work_item).await, nothing);
    farm.until_run_is("finished").await;
}

impl AzureRuns {
    /// A run with a clip that ends finished. `uploaded` is what `curl` prints with the login of each
    /// tenant, the default one first: the answer and its code.
    async fn finished_with_a_clip(uploaded: &[&str], tracker_writes: &str) -> AzureRuns {
        AzureRuns::finished_after_a_post(uploaded, tracker_writes, &json!({})).await
    }

    /// The same. `answer` has the fields of how the call ends that adds the thread.
    async fn finished_after_a_post(
        uploaded: &[&str],
        tracker_writes: &str,
        answer: &Value,
    ) -> AzureRuns {
        let seed = azure_seed("New", "ready-for-agent", "");
        let runs = AzureRuns::start(azure_run_scenario(&seed, &[], &json!({}))).await;
        let url = runs.remote.path().to_str().unwrap();
        let clone = runs.farm.clone.path();
        git(clone, &["remote", "set-url", "origin", AZURE_ORIGIN]);
        let skill = json!({"browserSkill": BROWSER_SKILL});
        assert_eq!(
            runs.farm.save(reqwest::Method::PUT, "/1", skill).await.0,
            200
        );
        git(clone, &["remote", "set-url", "origin", url]);
        let folder = runs.farm.data.path().join("runs/1");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("walk.webm"), CLIP).unwrap();
        let clip = folder.join("walk.webm").canonicalize().unwrap();

        let link = format!("{AZURE_URL}/_git/agents-farm/pullrequest/1");
        let opened = json!({"status": "done", "summary": "Opened.", "pullRequest": link});
        let claude = working(json!({
            "final-browser-check": clipped(&"walk.webm".into()),
            "draft-pr": {"outcome": opened},
        }));
        let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
        let mut thread = runs.clip_thread();
        let answer = answer.as_object().unwrap().clone();
        thread.as_object_mut().unwrap().extend(answer);
        let mut writes = vec![
            az_update(&CLAIM_AND_COMMIT, &claimed),
            az_patch(4, &[set_tags("")], 200, &json!({})),
            thread,
        ];
        let attachments = "https://dev.azure.com/acme/agents-farm/_apis/git/repositories/agents-farm/pullRequests/1/attachments";
        let mut uploads = vec![];
        // `expired` has no login any more, and each tenant has two subscriptions.
        let mut tenants = String::from("expired\n");
        for (at, answer) in uploaded.iter().enumerate() {
            let mut token = vec!["account", "get-access-token", "--resource"];
            token.push("499b84ac-1321-427f-aa17-267ca6975798");
            token.extend(["--query", "accessToken", "-o", "tsv"]);
            let tenant = format!("tenant-{at}");
            if at > 0 {
                token.extend(["--tenant", &tenant]);
            }
            writes.push(json!({"args": token, "stdout": format!("s3cret-{at}\n")}));
            uploads.push(
                json!({"stdout": answer, "input": AzureRuns::login(at), "args": [
                    "--disable", "--config", "-", "--silent", "--show-error", "--globoff",
                    "--request", "POST", "--header", "Content-Type: application/octet-stream",
                    "--upload-file", clip, "--write-out", "\n%{http_code}",
                    format!("{attachments}/run-1.webm?api-version=7.1"),
                ]}),
            );
            tenants += &format!("{tenant}\n{tenant}\n");
        }
        let default = ["account", "show", "--query", "tenantId", "-o", "tsv"];
        writes.push(json!({"args": default, "stdout": "tenant-0\n"}));
        let all = ["account", "list", "--query", "[].tenantId", "-o", "tsv"];
        writes.push(json!({"args": all, "stdout": tenants}));
        let mut scenario = azure_run_scenario(&seed, &writes, &claude);
        scenario["curl"] = uploads.into();
        runs.farm.host.script(&scenario);
        // Only here, since the fake agents of other tests call the host with the real one.
        let fake_curl = Path::new(env!("CARGO_MANIFEST_DIR")).join("fakes/curl");
        std::os::unix::fs::symlink(fake_curl, runs.fake_file("curl")).unwrap();
        let line = format!("AGENTS_FARM_TRACKER_WRITES={tracker_writes}\n");
        std::fs::write(runs.fake_file(".env"), line).unwrap();
        let mut settings = run_settings();
        settings["browserChecks"] = true.into();
        let (status, body) = runs.command("work", &settings).await;
        assert_eq!(status, 200, "{body}");
        runs.until_run_is("finished").await;
        runs
    }

    fn clip_thread(&self) -> Value {
        let content = format!("{CLIP_TEXT}\n\n[run-1.webm](https://dev.azure.com/acme/clip/1)");
        let comment = json!({"parentCommentId": 0, "content": content, "commentType": "text"});
        let args = ["devops", "invoke", "--area", "git"];
        let thread = ["--resource", "pullRequestThreads", "--api-version", "7.1"];
        let route = ["--route-parameters", "project=agents-farm"];
        let of_pull_request = ["repositoryId=agents-farm", "pullRequestId=1"];
        let args = [&args[..], &thread, &route, &of_pull_request].concat();
        let body = json!({"comments": [comment], "status": "closed"});
        az_call(&args, body, &json!({"id": 1}))
    }

    fn threads(&self) -> Vec<Value> {
        let mut calls = self.farm.host.calls("az");
        calls.retain(|call| call["az"].to_string().contains("pullRequestThreads"));
        calls
    }

    /// What `curl` reads from stdin with the login of a tenant.
    fn login(tenant: usize) -> String {
        format!("header = \"Authorization: Bearer s3cret-{tenant}\"\n")
    }

    fn logins(&self) -> Vec<Value> {
        let uploads = self.farm.host.calls("curl");
        uploads.iter().map(|call| call["input"].clone()).collect()
    }
}

const ATTACHED: &str = "{\"url\": \"https://dev.azure.com/acme/clip/1\"}\n201";

#[tokio::test]
async fn an_azure_devops_clip_is_attached_and_linked_from_one_closed_thread() {
    let runs = AzureRuns::finished_with_a_clip(&[ATTACHED], "on").await;

    wait_for(|| !runs.threads().is_empty()).await;
    let thread = runs.clip_thread();
    let expected = json!({"az": thread["args"], "input": thread["stdin"]});
    assert_eq!(runs.threads(), [expected]);
    let login = [AzureRuns::login(0)];
    assert_eq!(runs.logins(), login, "the token is no argument");
    let snapshot = snapshot_until(&runs.farm.host, |_| true).await;
    assert_eq!(snapshot["inbox"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_clip_goes_to_an_organization_in_another_tenant_of_the_login() {
    let sign_in = "<html>Sign in</html>\n203";
    let refused = "{\"message\": \"Not in this tenant.\"}\n401";
    let answers = [sign_in, refused, ATTACHED];

    let runs = AzureRuns::finished_with_a_clip(&answers, "on").await;

    wait_for(|| !runs.threads().is_empty()).await;
    assert_eq!(runs.logins(), [0, 1, 2].map(AzureRuns::login));
}

#[tokio::test]
async fn a_clip_that_no_tenant_may_attach_shows_the_first_error() {
    let [first, second] =
        ["first", "second"].map(|n| format!("{{\"message\": \"The {n}.\"}}\n403"));

    let runs = AzureRuns::finished_with_a_clip(&[&first, &second], "on").await;

    let body = clip_notice(&runs.farm.host).await;
    assert!(body.contains("The first."), "{body}");
    assert_eq!(runs.logins(), [0, 1].map(AzureRuns::login));
    assert_eq!(runs.threads(), [Value::Null; 0]);
}

#[tokio::test]
async fn a_clip_that_azure_devops_refuses_raises_a_notice_and_opens_no_thread() {
    let refused = "{\"message\": \"The attachment is too large.\"}\n413";

    let runs = AzureRuns::finished_with_a_clip(&[refused, ATTACHED], "on").await;

    let body = clip_notice(&runs.farm.host).await;
    let expected = "The clip is not on the pull request: The attachment is too large.";
    assert_eq!(body, expected);
    assert_eq!(runs.logins().len(), 1);
    assert_eq!(runs.threads(), [Value::Null; 0]);
}

#[tokio::test]
async fn a_clip_whose_thread_gets_no_answer_may_be_on_the_pull_request() {
    let lost = json!({"stdout": "", "stderr": "ERROR: Connection aborted.", "exit": 1});

    let runs = AzureRuns::finished_after_a_post(&[ATTACHED], "on", &lost).await;

    let body = clip_notice(&runs.farm.host).await;
    assert_eq!(body, format!("{MAY_BE_THERE} ERROR: Connection aborted."));
    assert_eq!(runs.threads().len(), 1);
}

#[tokio::test]
async fn with_tracker_writes_off_no_clip_goes_to_azure_devops() {
    let runs = AzureRuns::finished_with_a_clip(&[ATTACHED], "off").await;

    assert_eq!(runs.farm.host.calls("curl"), [Value::Null; 0]);
    assert_eq!(runs.threads(), [Value::Null; 0]);
    let snapshot = snapshot_until(&runs.farm.host, |_| true).await;
    assert_eq!(snapshot["inbox"].as_array().unwrap().len(), 1);
    let skipped = "tracker writes are off, skipped: the post of the clip of run 1";
    assert!(runs.farm.host.errors.lock().unwrap().contains(skipped));
}

/// A setup script that waits while the worktree has a file named `hold`.
fn held_setup() -> String {
    format!("{SETUP}; while test -f hold; do sleep 0.02; done; ! test -f broken")
}

#[tokio::test]
async fn setup_runs_again_on_a_finished_run_and_nothing_else_starts_meanwhile() {
    let farm = TriageFarm::with_setup("script", &held_setup(), json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("finished").await;
    farm.inbox_of(1).await;
    std::fs::write(farm.worktree().join("hold"), "").unwrap();

    assert_eq!(farm.command("setup", &json!({})).await.0, 200);

    let run = farm.until_run_is_at("running", "setup").await;
    let of_setup = json!({"stage": "setup", "agents": [7]});
    assert_eq!(run["stages"][0], of_setup);
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    assert_eq!(farm.work().await.0, 409);
    assert_eq!(farm.command("setup", &json!({})).await.0, 409);
    std::fs::remove_file(farm.worktree().join("hold")).unwrap();
    farm.until_run_is_at("finished", "summary").await;
    let setups = farm.setups();
    assert_eq!(setups.len(), 2);
    assert_eq!(setups[0], setups[1]);
    farm.inbox_of(1).await;
    assert_eq!(farm.work().await.0, 200);
}

#[tokio::test]
async fn setup_runs_again_on_a_paused_run_which_then_retries_its_own_stage() {
    let blocked = json!({"status": "blocked", "summary": "The app is down."});
    let stages = json!({"implement": {"outcome": blocked}});
    let farm = TriageFarm::with_setup("script", &held_setup(), stages).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("paused").await;
    std::fs::write(farm.worktree().join("hold"), "").unwrap();

    assert_eq!(farm.command("setup", &json!({})).await.0, 200);

    farm.until_run_is_at("running", "setup").await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 409);
    std::fs::remove_file(farm.worktree().join("hold")).unwrap();
    farm.until_run_is_at("paused", "implement").await;
    farm.inbox_of(1).await;
    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    let prompts = farm.prompts();
    assert!(prompts[2].contains("You are the implement agent"));
    assert!(prompts[2].contains("The app is down."));
    assert!(prompts[2].contains("What verify found."));
}

#[tokio::test]
async fn a_second_setup_that_fails_says_so_in_a_notice_and_leaves_the_run_as_it_was() {
    let farm = TriageFarm::with_setup("script", &held_setup(), json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("finished").await;
    std::fs::write(farm.worktree().join("broken"), "").unwrap();

    assert_eq!(farm.command("setup", &json!({})).await.0, 200);

    let notice = farm.inbox_of(2).await.remove(1);
    assert_eq!(notice["reason"], "setup failed");
    assert_eq!(notice["title"], "Worktree setup failed");
    assert_eq!(notice["actions"], json!(["dismiss"]));
    assert!(notice["body"].as_str().unwrap().contains("exit status: 1"));
    farm.until_run_is_at("finished", "summary").await;
    let dismiss = format!("/api/inbox/{}/dismiss", notice["id"]);
    let answer = send(reqwest::Method::POST, &farm.host, &dismiss, &json!({})).await;
    assert_eq!(answer.0, 200);
    farm.inbox_of(1).await;
}

#[tokio::test]
async fn a_second_setup_skill_takes_a_farmhand_until_it_ends_and_stop_ends_only_the_setup() {
    let farm = TriageFarm::with_setup("skill", SETUP_SKILL, json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("finished").await;
    let stuck = json!({"setup": {"until": "/never"}});
    farm.host.script(&TriageFarm::held_scenario(stuck));

    assert_eq!(farm.command("setup", &json!({})).await.0, 200);

    farm.until_run_is_at("running", "setup").await;
    let busy = busy_farmhands(&farm.host).await;
    assert_eq!(busy.as_array().unwrap().len(), 1);
    assert_eq!(busy[0]["workItem"], TRIAGED);
    assert_eq!(busy[0]["planted"], false);
    farm.until_agent_spoke(7).await;
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    farm.until_run_is_at("finished", "summary").await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
}

#[tokio::test]
async fn a_second_setup_skill_of_a_paused_run_takes_a_free_farmhand_too() {
    let failed = json!({"status": "failed", "summary": "It broke."});
    let stages = json!({"implement": {"outcome": failed}});
    let farm = TriageFarm::with_setup("skill", SETUP_SKILL, stages).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("paused").await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    let triages = claimed_with_items(json!({"until": "/never"}), 100..112);
    farm.host.script(&triages);
    for number in 100..112 {
        assert_eq!(farm.plant_item(number).await.0, 200);
    }

    let (status, body) = farm.command("setup", &json!({})).await;

    assert_eq!(status, 409);
    let all_busy = json!({"error": "all 12 farmhands are busy"});
    assert_eq!(body, all_busy);
    let run = farm.until_run_is_at("paused", "implement").await;
    assert_eq!(run["stages"][0]["agents"], json!([1]), "none was started");
    assert_eq!(farm.command_of(6, "stop", &json!({})).await.0, 200);
    wait_for(|| farm.host.calls("claude").len() == 15).await;
    let replay = farm.fake_file("replay");
    let input = json!({"questions": [question("Which?", false)]});
    let ask = request("ask", "AskUserQuestion", &input);
    std::fs::write(&replay, format!("{ask}\n{{\"type\":\"result\"}}")).unwrap();
    let asks = json!({"setup": {"replay": replay, "asks": true}});
    farm.host.script(&TriageFarm::held_scenario(asks));
    assert_eq!(farm.command("setup", &json!({})).await.0, 200);
    farm.until_run_is_at("running", "setup").await;
    assert_eq!(farmhands_by_item(&farm.host).await[&TRIAGED], 4);
    let entries = farm.inbox_of(2).await;
    let asked = entries.iter().find(|e| e["kind"] == "question").unwrap();
    let busy = busy_farmhands(&farm.host).await;
    let mut busy = busy.as_array().unwrap().iter();
    let of_the_setup = busy.find(|b| b["workItem"] == TRIAGED).unwrap();
    assert_eq!(of_the_setup["waitingOnDev"], true);
    assert_eq!(farm.answer(asked, &["One"]).await, 200);
    farm.until_run_is_at("paused", "implement").await;
    let busy = farmhands_by_item(&farm.host).await;
    assert_eq!((busy.len(), busy.get(&TRIAGED)), (11, None));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    let busy = farmhands_by_item(&farm.host).await;
    assert_eq!((busy.len(), busy[&TRIAGED]), (12, 4));
}

#[tokio::test]
async fn a_stop_during_the_second_setup_of_a_paused_run_stops_the_run() {
    let failed = json!({"status": "failed", "summary": "It broke."});
    let stages = json!({"implement": {"outcome": failed}});
    let farm = TriageFarm::with_setup("script", &held_setup(), stages).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("paused").await;
    std::fs::write(farm.worktree().join("hold"), "").unwrap();
    assert_eq!(farm.command("setup", &json!({})).await.0, 200);
    farm.until_run_is_at("running", "setup").await;

    assert_eq!(farm.command("stop", &json!({})).await.0, 200);

    farm.until_run_is_at("stopped", "implement").await;
    farm.inbox_of(0).await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
}

#[tokio::test]
async fn setup_is_refused_without_an_entry_a_worktree_or_an_idle_run() {
    let farm = TriageFarm::held(json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("finished").await;
    assert_eq!(farm.command("setup", &json!({})).await.0, 409, "no entry");

    let stages = json!({"implement": {"until": "/never"}});
    let farm = TriageFarm::with_setup("script", SETUP, stages).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(3).await;
    assert_eq!(farm.command("setup", &json!({})).await.0, 409, "live agent");
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    let (status, body) = farm.command("setup", &json!({})).await;
    assert_eq!(status, 409, "no worktree");
    assert!(body["error"].as_str().unwrap().contains("gone"), "{body}");

    let farm = TriageFarm::with_setup("script", "exit 1", json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("paused").await;
    let (status, body) = farm.command("setup", &json!({})).await;
    assert_eq!(status, 409, "paused at its setup: {body}");
}

#[tokio::test]
async fn an_older_run_has_no_app_and_no_setup_once_a_later_one_has_the_worktree() {
    let farm = TriageFarm::stopped().await;
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    let none = json!({"worktreeSetup": null});
    assert_eq!(farm.save_settings(none).await.0, 200);

    farm.work_again().await;

    let poll = poll_until(&farm.host, |_| true).await;
    for run in poll["runs"][TRIAGED.to_string()].as_array().unwrap() {
        assert_eq!(run["port"], Value::Null, "{run}");
    }
    let (status, body) = farm.command("setup", &json!({})).await;
    assert_eq!(status, 409, "{body}");
    assert!(farm.setups().is_empty());
}

const COMMIT: &str =
    "git -c user.name=t -c user.email=t@example.com commit -q --allow-empty -m built";

/// The dev's closed work item, whose pull request was merged with `head` as its last commit.
fn merged(head: &str) -> Value {
    let mut facts = closed("COMPLETED");
    facts["closedByPullRequestsReferences"] = json!({"nodes": [
        {"isDraft": false, "state": "MERGED", "url": PULL_REQUEST, "headRefOid": head}]});
    facts
}

impl TriageFarm {
    /// Its one run got done and pushed one commit. `entries` are project settings.
    async fn drafted(entries: Value) -> TriageFarm {
        let push = format!("git push -q -u origin {BRANCH}");
        let stages = json!({"implement": {"run": COMMIT}, "draft-pr": {"run": push}});
        let farm = TriageFarm::held(stages).await;
        assert_eq!(farm.save_settings(entries).await.0, 200);
        assert_eq!(farm.work().await.0, 200);
        farm.until_run_is("finished").await;
        let run_finished = farm.inbox_of(1).await.remove(0);
        let dismiss = format!("/api/inbox/{}/dismiss", run_finished["id"]);
        let answer = send(reqwest::Method::POST, &farm.host, &dismiss, &json!({})).await;
        assert_eq!(answer.0, 200);
        farm
    }

    fn head_commit(&self) -> String {
        git(&self.worktree(), &["rev-parse", "HEAD"])
    }

    fn show(&self, facts: Value) {
        let scenario = triage_scenario(facts, &[RELEASE], working(json!({})));
        self.host.script(&scenario);
    }

    /// As GitHub does it: the default branch gets one new commit, and the pull request's own branch
    /// goes. `stages` is for `working`.
    fn squash_merge(&self, stages: Value) {
        let head = self.head_commit();
        let tree = format!("{head}^{{tree}}");
        let clone = self.clone.path();
        let squashed = git(
            clone,
            &["commit-tree", &tree, "-p", "HEAD", "-m", "squashed"],
        );
        let main = format!("{squashed}:refs/heads/main");
        git(
            clone,
            &["push", "-q", "origin", &main, &format!(":{BRANCH}")],
        );
        let scenario = triage_scenario(merged(&head), &[], working(stages));
        self.host.script(&scenario);
    }
}

#[tokio::test]
async fn a_squash_merge_takes_a_clean_worktree_and_its_branch_away_unasked() {
    let farm = TriageFarm::drafted(json!({})).await;

    farm.squash_merge(json!({}));

    wait_for(|| !farm.worktree().exists()).await;
    wait_for(|| !farm.has_branch(BRANCH)).await;
    assert_eq!(farm.worktrees(), 0);
    farm.inbox_of(0).await;
}

impl TriageFarm {
    async fn tear_down(&self) -> (u16, Value) {
        let path = format!("/api/projects/1/work-items/{TRIAGED}/teardown");
        send(reqwest::Method::POST, &self.host, &path, &json!({})).await
    }

    async fn unsaved(&self) -> (u16, Value) {
        let path = format!("/api/projects/1/work-items/{TRIAGED}/unsaved");
        send(reqwest::Method::GET, &self.host, &path, &json!({})).await
    }

    /// Once the host is through with a poll of these facts: the second title comes a poll later.
    async fn polled(&self, facts: &Value) {
        for title in ["one poll", "one more"] {
            let mut facts = facts.clone();
            facts["title"] = title.into();
            self.show(facts);
            let shown = |poll: &Value| item(poll, TRIAGED).is_some_and(|w| w["title"] == title);
            poll_until(&self.host, shown).await;
        }
    }

    async fn teardown_notice(&self) -> Value {
        let notice = self.inbox_of(1).await.remove(0);
        assert_eq!(notice["reason"], "teardown due", "{notice}");
        assert_eq!(notice["actions"], json!(["teardown"]));
        assert_eq!(notice["workItem"], TRIAGED);
        assert_eq!(notice["run"], Value::Null);
        notice
    }

    fn restarted(mut self, scenario: Value) -> TriageFarm {
        drop(self.host);
        self.host = Host::start_with(self.data.path(), scenario);
        self
    }
}

#[tokio::test]
async fn a_merge_with_uncommitted_work_waits_for_the_devs_click() {
    let farm = TriageFarm::drafted(json!({})).await;
    std::fs::write(farm.worktree().join("notes.md"), "mine").unwrap();

    farm.squash_merge(json!({}));

    let notice = farm.teardown_notice().await;
    assert!(
        notice["body"].as_str().unwrap().contains("?? notes.md"),
        "{notice}"
    );
    assert!(farm.worktree().join("notes.md").exists());
    let unsaved = json!({"uncommitted": ["?? notes.md"], "lost": [], "commits": []});
    assert_eq!(farm.unsaved().await, (200, unsaved));

    assert_eq!(farm.tear_down().await.0, 200);
    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
    wait_for(|| !farm.has_branch(BRANCH)).await;
}

#[tokio::test]
async fn a_worktree_that_an_agent_made_in_its_own_waits_for_the_devs_click() {
    let farm = TriageFarm::drafted(json!({})).await;
    let add = ["worktree", "add", "-q", "-b"];
    for name in ["try", "gone"] {
        let place = format!(".claude/worktrees/{name}");
        git(&farm.worktree(), &[&add[..], &[name, &place]].concat());
    }
    let nested = farm.worktree().join(".claude/worktrees");
    std::fs::write(nested.join("try/notes.md"), "mine").unwrap();
    std::fs::remove_dir_all(nested.join("gone")).unwrap();

    let held = "a git worktree of its own: .claude/worktrees/try";
    let unsaved = json!({"uncommitted": [held], "lost": [], "commits": []});
    assert_eq!(farm.unsaved().await, (200, unsaved));

    farm.squash_merge(json!({}));

    let notice = farm.teardown_notice().await;
    assert!(notice["body"].as_str().unwrap().contains(held), "{notice}");
    assert!(nested.join("try/notes.md").exists());

    assert_eq!(farm.tear_down().await.0, 200);
    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
}

#[tokio::test]
async fn a_file_that_only_the_factorys_rule_hides_waits_for_the_devs_click() {
    let farm = TriageFarm::drafted(json!({})).await;
    let hidden = farm.worktree().join(".claude/worktrees");
    std::fs::create_dir_all(&hidden).unwrap();
    let nothing = json!({"uncommitted": [], "lost": [], "commits": []});
    assert_eq!(farm.unsaved().await, (200, nothing));

    std::fs::write(hidden.join("notes.md"), "mine").unwrap();
    git(&hidden, &["init", "-q", "other"]);
    std::fs::write(hidden.join("other/notes.md"), "mine").unwrap();

    let held = [
        "?? .claude/worktrees/notes.md",
        "?? .claude/worktrees/other/",
    ];
    let unsaved = json!({"uncommitted": held, "lost": [], "commits": []});
    assert_eq!(farm.unsaved().await, (200, unsaved));

    farm.squash_merge(json!({}));

    let notice = farm.teardown_notice().await;
    let body = notice["body"].as_str().unwrap();
    assert!(held.iter().all(|line| body.contains(line)), "{notice}");
    assert!(hidden.join("notes.md").exists());

    assert_eq!(farm.tear_down().await.0, 200);
    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
}

#[tokio::test]
async fn a_merge_that_misses_a_commit_waits_for_the_dev_and_the_branch_outlives_the_teardown() {
    let farm = TriageFarm::drafted(json!({})).await;
    let pushed = farm.head_commit();
    git(
        &farm.worktree(),
        &["commit", "-q", "--allow-empty", "-m", "late"],
    );
    let late = farm.head_commit();

    farm.show(merged(&pushed));

    let notice = farm.teardown_notice().await;
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("late") && !body.contains("built"), "{body}");
    let (status, unsaved) = farm.unsaved().await;
    assert_eq!((status, &unsaved["uncommitted"]), (200, &json!([])));
    assert_eq!(unsaved["commits"].as_array().unwrap().len(), 1);

    assert_eq!(farm.tear_down().await.0, 200);
    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
    let kept = git(farm.clone.path(), &["rev-parse", BRANCH]);
    assert_eq!(kept, late);
}

#[tokio::test]
async fn a_merge_is_raised_once_and_a_folder_deleted_by_hand_closes_its_notice() {
    let farm = TriageFarm::drafted(json!({})).await;
    let notes = farm.worktree().join("notes.md");
    std::fs::write(&notes, "mine").unwrap();
    farm.squash_merge(json!({}));
    let notice = farm.teardown_notice().await;

    // Clean now, but the merge has had its turn, before a restart and after.
    std::fs::remove_file(&notes).unwrap();
    let facts = merged(&farm.head_commit());
    farm.polled(&facts).await;
    let farm = farm.restarted(triage_scenario(facts.clone(), &[], json!({})));
    farm.polled(&facts).await;
    assert_eq!(farm.teardown_notice().await["id"], notice["id"]);
    assert!(farm.worktree().exists());

    std::fs::remove_dir_all(farm.worktree()).unwrap();
    farm.inbox_of(0).await;
    let (status, body) = farm.tear_down().await;
    assert_eq!(status, 404, "{body}");
}

#[tokio::test]
async fn a_merge_first_seen_after_a_restart_still_tears_down() {
    let farm = TriageFarm::drafted(json!({})).await;

    let scenario = triage_scenario(merged(&farm.head_commit()), &[], json!({}));
    let farm = farm.restarted(scenario);

    wait_for(|| !farm.worktree().exists()).await;
    wait_for(|| !farm.has_branch(BRANCH)).await;
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn a_work_item_that_ends_without_a_merge_keeps_its_worktree_and_says_so() {
    let mut half_merged = merged("0123456789012345678901234567890123456789");
    half_merged["closedByPullRequestsReferences"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(
            json!({"isDraft": false, "state": "CLOSED", "url": IN_ANOTHER_REPO, "headRefOid": ""}),
        );
    for ended in [closed("COMPLETED"), closed("NOT_PLANNED"), half_merged] {
        let farm = TriageFarm::drafted(json!({})).await;
        farm.show(ended.clone());

        let notice = farm.teardown_notice().await;

        assert!(farm.worktree().exists(), "{ended}");
        let body = notice["body"].as_str().unwrap();
        assert!(body.contains("not seen every pull request"), "{body}");
    }
}

#[tokio::test]
async fn the_dev_tears_down_any_worktree_that_has_no_unfinished_run() {
    let farm = TriageFarm::stopped().await;
    let listed = |poll: &Value| poll["worktrees"][TRIAGED.to_string()].clone();
    let idle = json!({"tearingDown": false, "waiting": false});
    assert_eq!(listed(&poll_until(&farm.host, |_| true).await), idle);
    farm.host.script(&TriageFarm::held_scenario(
        json!({"implement": {"until": "/never"}}),
    ));
    assert_eq!(farm.work().await.0, 200);
    let (status, body) = farm.tear_down().await;
    assert_eq!(status, 409, "{body}");
    assert_eq!(farm.command_of(2, "stop", &json!({})).await.0, 200);

    assert_eq!(farm.tear_down().await.0, 200);

    poll_until(&farm.host, |poll| listed(poll) == Value::Null).await;
    assert!(!farm.worktree().exists());
    assert_eq!(farm.latest_run().await["port"], Value::Null);
    assert!(farm.has_branch(BRANCH), "its commit is nowhere else");
}

#[tokio::test]
async fn a_teardown_that_git_left_half_done_ends_with_the_devs_next_click() {
    let farm = TriageFarm::stopped().await;
    let cache = farm.worktree().join("cache");
    std::fs::create_dir(&cache).unwrap();
    std::fs::write(cache.join("entry"), "").unwrap();
    let allow = |mode| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        std::fs::set_permissions(&cache, mode).unwrap();
    };
    allow(0o555);
    assert_eq!(farm.tear_down().await.0, 200);
    let notice = farm.teardown_notice().await;
    allow(0o755);
    assert!(
        notice["body"].as_str().unwrap().contains("failed"),
        "{notice}"
    );
    assert_eq!(farm.worktrees(), 0, "git has forgotten it");
    assert!(cache.exists());

    assert_eq!(farm.tear_down().await.0, 200);

    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
}

#[tokio::test]
async fn no_teardown_script_runs_in_a_folder_that_is_no_worktree_any_more() {
    let farm = TriageFarm::stopped().await;
    let ran = farm.fake_file("ran");
    let script = teardown_script(&format!("touch '{ran}'"));
    assert_eq!(farm.save_settings(script).await.0, 200);
    std::fs::remove_file(farm.worktree().join(".git")).unwrap();

    assert_eq!(farm.tear_down().await.0, 200);

    wait_for(|| !farm.worktree().exists() || Path::new(&ran).exists()).await;
    assert!(!Path::new(&ran).exists(), "git there acts on the clone");
    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
}

#[tokio::test]
async fn a_commit_on_no_branch_counts_as_lost_with_the_worktree() {
    let farm = TriageFarm::drafted(json!({})).await;
    let commit = ["commit", "-q", "--allow-empty", "-m"];
    git(
        &farm.worktree(),
        &[&commit[..], &["on the branch"]].concat(),
    );
    git(&farm.worktree(), &["checkout", "-q", "--detach"]);
    git(&farm.worktree(), &[&commit[..], &["on no branch"]].concat());

    let (status, unsaved) = farm.unsaved().await;

    assert_eq!(status, 200, "{unsaved}");
    let named = |list: &str, commit: &str| {
        let list = unsaved[list].as_array().unwrap();
        list.len() == 1 && list[0].as_str().unwrap().ends_with(commit)
    };
    assert!(named("lost", " on no branch"), "{unsaved}");
    assert!(named("commits", " on the branch"), "{unsaved}");
}

/// A drafted run whose pushed branch has the submodule `library`.
async fn drafted_with_a_submodule() -> TriageFarm {
    let library = tempfile::tempdir().unwrap();
    git(library.path(), &["init", "-q", "-b", "main"]);
    git(library.path(), &COMMIT_IN_LIBRARY);
    let farm = TriageFarm::drafted(json!({})).await;
    let add = ["-c", "protocol.file.allow=always", "submodule", "add", "-q"];
    let from = library.path().to_str().unwrap();
    git(&farm.worktree(), &[&add[..], &[from, "library"]].concat());
    git(&farm.worktree(), &["commit", "-q", "-m", "with a library"]);
    git(&farm.worktree(), &["push", "-q", "origin", BRANCH]);
    farm
}

const COMMIT_IN_LIBRARY: [&str; 5] = ["commit", "-q", "--allow-empty", "-m", "only here"];

fn commit_on_a_side_branch(library: &Path) {
    git(library, &["checkout", "-q", "-b", "side"]);
    git(library, &COMMIT_IN_LIBRARY);
    git(library, &["checkout", "-q", "main"]);
}

#[tokio::test]
async fn a_submodule_goes_with_a_clean_worktree() {
    let farm = drafted_with_a_submodule().await;
    farm.squash_merge(json!({}));
    wait_for(|| !farm.worktree().exists()).await;
    farm.inbox_of(0).await;
}

/// What `work` leaves in the submodule keeps the worktree, and the Notice names it as `named`.
async fn a_submodule_keeps_its_worktree(work: impl Fn(&Path), named: &str) {
    let farm = drafted_with_a_submodule().await;
    work(&farm.worktree().join("library"));
    farm.squash_merge(json!({}));
    let notice = farm.teardown_notice().await;
    assert!(notice["body"].as_str().unwrap().contains(named), "{notice}");
    assert!(farm.worktree().exists());
}

#[tokio::test]
async fn a_submodule_with_a_commit_of_its_own_keeps_the_worktree() {
    a_submodule_keeps_its_worktree(commit_on_a_side_branch, "only here").await;
}

#[tokio::test]
async fn a_commit_in_a_submodule_that_is_not_checked_out_keeps_the_worktree() {
    let work = |library: &Path| {
        commit_on_a_side_branch(library);
        let worktree = library.parent().unwrap();
        git(worktree, &["submodule", "--quiet", "deinit", "library"]);
    };
    a_submodule_keeps_its_worktree(work, "only here").await;
}

#[tokio::test]
async fn a_stash_in_a_submodule_keeps_the_worktree() {
    let work = |library: &Path| {
        std::fs::write(library.join("notes.md"), "mine").unwrap();
        git(library, &["stash", "-q", "--include-untracked"]);
    };
    a_submodule_keeps_its_worktree(work, "WIP on main").await;
}

#[tokio::test]
async fn a_file_that_git_settings_hide_in_a_submodule_keeps_the_worktree() {
    let work = |library: &Path| {
        let worktree = library.parent().unwrap();
        git(worktree, &["mv", "library", "a|w b;$(c)"]);
        let library = worktree.join("a|w b;$(c)");
        git(&library, &["config", "status.showUntrackedFiles", "no"]);
        std::fs::write(library.join("møte.md"), "mine").unwrap();
    };
    a_submodule_keeps_its_worktree(work, "a|w b;$(c): ?? møte.md").await;
}

#[tokio::test]
async fn an_app_that_outlives_the_teardown_is_named_by_its_port() {
    let farm = TriageFarm::stopped().await;
    let port = farm.latest_run().await["port"].as_u64().unwrap();
    let app = std::net::TcpListener::bind(("127.0.0.1", port as u16)).unwrap();

    assert_eq!(farm.tear_down().await.0, 200);

    let notice = farm.inbox_of(1).await.remove(0);
    drop(app);
    assert!(!farm.worktree().exists());
    assert_eq!(
        (&notice["reason"], &notice["actions"], &notice["workItem"]),
        (&json!("port in use"), &json!(["dismiss"]), &json!(TRIAGED))
    );
    assert!(
        notice["body"].as_str().unwrap().contains(&port.to_string()),
        "{notice}"
    );
    let dismiss = format!("/api/inbox/{}/dismiss", notice["id"]);
    let answer = send(reqwest::Method::POST, &farm.host, &dismiss, &json!({})).await;
    assert_eq!(answer.0, 200);
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn an_app_that_outlives_the_teardown_is_named_after_a_new_run_too() {
    let farm = TriageFarm::stopped().await;
    let port = farm.latest_run().await["port"].as_u64().unwrap();
    let _app = std::net::TcpListener::bind(("127.0.0.1", port as u16)).unwrap();
    assert_eq!(farm.tear_down().await.0, 200);
    let torn_down = |poll: &Value| poll["worktrees"] == json!({});
    poll_until(&farm.host, torn_down).await;

    assert_eq!(farm.work().await.0, 200);

    let named = |s: &Value| {
        let inbox = s["inbox"].as_array().unwrap();
        inbox.iter().any(|entry| entry["reason"] == "port in use")
    };
    snapshot_until(&farm.host, named).await;
}

#[tokio::test]
async fn an_open_page_hears_of_a_worktree_that_was_deleted_by_hand() {
    let farm = TriageFarm::drafted(json!({})).await;
    let mut page = EventStream::open(&farm.host).await;

    std::fs::remove_dir_all(farm.worktree()).unwrap();

    page.find(|name, data| {
        let snapshot: Value = serde_json::from_str(data).unwrap_or_default();
        let is_gone = snapshot["farm"]["polls"]["1"]["worktrees"] == json!({});
        (name == "snapshot" && is_gone).then_some(())
    })
    .await;
}

#[tokio::test]
async fn a_remote_that_never_answers_leaves_the_worktree_to_the_dev() {
    let farm = TriageFarm::drafted(json!({})).await;
    let silent = "sleep 25; git-upload-pack";
    let clone = farm.clone.path();
    git(clone, &["config", "remote.origin.uploadpack", silent]);

    farm.show(merged(&farm.head_commit()));

    let notice = farm.teardown_notice().await;
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("took longer than"), "{body}");
    assert!(farm.worktree().exists());
}

#[tokio::test]
async fn a_pull_request_that_was_closed_before_a_run_and_merged_after_it_ends_the_worktree() {
    let farm = TriageFarm::drafted(json!({})).await;
    let mut closed = facts(&[], &["kurokeita"]);
    closed["closedByPullRequestsReferences"] = json!({"nodes": [
        {"isDraft": false, "state": "CLOSED", "url": PULL_REQUEST, "headRefOid": ""}]});
    farm.show(closed);
    farm.work_again().await;

    farm.squash_merge(json!({}));

    wait_for(|| !farm.worktree().exists()).await;
}

#[tokio::test]
async fn an_old_merge_does_not_end_the_worktree_of_a_later_run() {
    let farm = TriageFarm::drafted(json!({})).await;
    let mut reopened = merged(&farm.head_commit());
    reopened["state"] = "OPEN".into();
    std::fs::write(farm.worktree().join("notes.md"), "mine").unwrap();
    farm.show(reopened.clone());
    farm.teardown_notice().await;
    std::fs::remove_file(farm.worktree().join("notes.md")).unwrap();

    farm.work_again().await;
    let run_finished = farm.inbox_of(1).await.remove(0);
    assert_eq!(run_finished["reason"], "run finished");

    farm.polled(&reopened).await;
    assert!(farm.worktree().exists());
    assert_eq!(farm.inbox_of(1).await[0]["id"], run_finished["id"]);
}

fn teardown_script(text: &str) -> Value {
    json!({ "worktreeTeardown": script_running(text) })
}

#[tokio::test]
async fn a_failed_teardown_script_shows_its_error_and_runs_again_on_the_devs_click() {
    let fails = "echo \"no database behind $WORKTREE_PORT\"; exit 3";
    let farm = TriageFarm::drafted(teardown_script(fails)).await;
    let port = farm.host.calls("claude")[0]["port"].clone();

    farm.squash_merge(json!({}));

    let notice = farm.teardown_notice().await;
    let error = format!("no database behind {}", port.as_str().unwrap());
    assert!(
        notice["body"].as_str().unwrap().contains(&error),
        "{notice}"
    );
    assert!(farm.worktree().exists());

    let stays = farm.save_settings(teardown_script("true")).await;
    assert_eq!(stays.0, 200);
    assert_eq!(farm.tear_down().await.0, 200);
    let still_there = |s: &Value| {
        let body = s["inbox"][0]["body"].as_str();
        body.is_some_and(|b| b.contains("ended well") && b.contains("still there"))
    };
    snapshot_until(&farm.host, still_there).await;

    let removes = farm.save_settings(teardown_script("rm -rf \"$PWD\"")).await;
    assert_eq!(removes.0, 200);
    assert_eq!(farm.tear_down().await.0, 200);
    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
    assert!(farm.has_branch(BRANCH), "the script decides what goes");
    assert_eq!(farm.host.calls("claude").len(), STAGES.len());
    let run = farm.latest_run().await;
    assert_eq!(
        (&run["state"], &run["stage"]),
        (&json!("finished"), &json!("summary"))
    );
    assert_eq!(
        run["stages"][5],
        json!({"stage": "teardown", "agents": [8]}),
        "{run}"
    );
}

#[tokio::test]
async fn a_stopped_teardown_script_leaves_the_notice() {
    let farm = TriageFarm::drafted(teardown_script("sleep 60")).await;
    assert_eq!(farm.tear_down().await.0, 200);
    farm.until_run_is_at("running", "teardown").await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    let (status, body) = farm.work().await;
    assert_eq!(status, 409, "{body}");

    assert_eq!(farm.command("stop", &json!({})).await.0, 200);

    let notice = farm.teardown_notice().await;
    assert!(
        notice["body"].as_str().unwrap().contains("You stopped"),
        "{notice}"
    );
    farm.until_run_is_at("finished", "summary").await;
    assert!(farm.worktree().exists());
}

#[tokio::test]
async fn a_merge_does_not_repeat_a_teardown_that_failed_on_the_devs_click() {
    let farm = TriageFarm::drafted(json!({})).await;
    let ran = farm.fake_file("ran");
    let fails = teardown_script(&format!("echo once >> '{ran}'; exit 1"));
    assert_eq!(farm.save_settings(fails).await.0, 200);
    assert_eq!(farm.tear_down().await.0, 200);
    let failed = farm.teardown_notice().await;

    farm.polled(&merged(&farm.head_commit())).await;
    let idle = |poll: &Value| poll["worktrees"]["41"]["tearingDown"] == false;
    poll_until(&farm.host, idle).await;

    assert_eq!(farm.teardown_notice().await["id"], failed["id"]);
    assert_eq!(std::fs::read_to_string(ran).unwrap(), "once\n");
}

#[tokio::test]
async fn a_restart_ends_the_teardown_script_that_was_under_way() {
    let slow = "sleep 1; echo $$ > script.pid; sleep 20; rm -rf \"$PWD\"";
    let farm = TriageFarm::drafted(teardown_script(slow)).await;
    assert_eq!(farm.tear_down().await.0, 200);
    let pid = farm.pids_in("script.pid", 1).await.remove(0);
    assert!(is_alive(&pid));

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    wait_for(|| !is_alive(&pid)).await;
    assert!(farm.worktree().exists());
    let notice = farm.teardown_notice().await;
    assert!(
        notice["body"].as_str().unwrap().contains("restarted"),
        "{notice}"
    );
}

#[tokio::test]
async fn a_restart_that_ends_a_clicked_plain_teardown_says_so() {
    let farm = TriageFarm::drafted(json!({})).await;
    farm.silence_the_remote();
    assert_eq!(farm.tear_down().await.0, 200);
    wait_for(|| !farm.pids_of_fetches().is_empty()).await;

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    drop(Sleepers(farm.pids_of_fetches()));
    let notice = farm.teardown_notice().await;
    assert!(
        notice["body"].as_str().unwrap().contains("restarted"),
        "{notice}"
    );
    assert!(farm.worktree().exists());

    let speaks = ["config", "--unset", "remote.origin.uploadpack"];
    git(farm.clone.path(), &speaks);
    assert_eq!(farm.tear_down().await.0, 200);
    farm.inbox_of(0).await;
    assert!(!farm.worktree().exists());
    let is_asked = || -> bool {
        let asked = "SELECT teardown_asked FROM runs";
        farm.db().query_row(asked, [], |r| r.get(0)).unwrap()
    };
    wait_for(|| !is_asked()).await;
}

impl TriageFarm {
    /// From here on the `git worktree remove` of a teardown waits. Returns once one does, after `start`,
    /// and the factory is killed. Also what ends that git, and the file that lets it go on.
    async fn cut_off_in_its_removal(
        &mut self,
        start: impl AsyncFnOnce(&TriageFarm),
    ) -> (Sleepers, std::path::PathBuf) {
        let [pid, go] = ["remover", "go"].map(|name| self.data.path().join(name));
        let waits = format!(
            "echo $$ > '{}'; while ! test -f '{}'; do sleep 0.02; done",
            pid.display(),
            go.display()
        );
        self.before_each_removal(&waits);
        start(self).await;
        let remover = || std::fs::read_to_string(&pid).unwrap_or_default();
        wait_for(|| remover().ends_with('\n')).await;
        self.kill_the_factory();
        (Sleepers(vec![remover().trim().parse().unwrap()]), go)
    }

    /// From here on each `git worktree remove` of the factory runs the shell command `first`.
    fn before_each_removal(&self, first: &str) {
        let script = format!(
            "#!/bin/sh\nPATH=${{PATH#*:}}\ncase \"$*\" in *'worktree remove'*) {first};; esac\nexec git \"$@\"\n"
        );
        self.host.replace("git", &script);
    }

    /// Once a poll has seen that the worktree is gone. A look at its branch holds the work item.
    async fn until_no_branch_is_looked_at(&self) {
        self.polled(&facts(&[], &["kurokeita"])).await;
        poll_until(&self.host, |poll| poll["worktrees"] == json!({})).await;
    }

    async fn clicked(&self) {
        assert_eq!(self.tear_down().await.0, 200);
    }
}

#[tokio::test]
async fn a_plain_teardown_that_a_restart_cut_off_takes_the_branch_away_once_git_got_done() {
    for order in [
        "git ends before the restart",
        "git ends after the restart",
        "git is killed halfway, and the dev clicks again",
        "the merge is squashed",
    ] {
        let mut farm = TriageFarm::drafted(json!({})).await;
        let head = farm.head_commit();
        let mut facts = TriageFarm::held_scenario(json!({}));
        let (git, go) = if order == "the merge is squashed" {
            facts = triage_scenario(merged(&head), &[], json!({}));
            let merge = async |farm: &TriageFarm| farm.squash_merge(json!({}));
            farm.cut_off_in_its_removal(merge).await
        } else {
            farm.cut_off_in_its_removal(TriageFarm::clicked).await
        };
        let let_go = || std::fs::write(&go, "").unwrap();
        let halfway = order.starts_with("git is killed");
        let after = order == "git ends after the restart";
        if halfway {
            drop(git);
            forget_the_worktree(&farm, "work");
        } else if !after {
            let_go();
            wait_for(|| !farm.worktree().exists()).await;
        }
        assert!(farm.has_branch(BRANCH), "{order}");

        let farm = farm.restarted(facts);

        if halfway || after {
            farm.teardown_notice().await;
            assert!(farm.has_branch(BRANCH), "{order}");
        }
        if halfway {
            farm.clicked().await;
        } else if after {
            let_go();
        }
        wait_for(|| !farm.has_branch(BRANCH)).await;
        assert!(!farm.worktree().exists(), "{order}");
        farm.inbox_of(0).await;
    }
}

#[tokio::test]
async fn a_branch_that_a_cut_off_teardown_cannot_delete_stays_and_is_named_once() {
    for (why, names) in [
        ("a commit is nowhere else", "half done"),
        ("the remote is gone", "could not check"),
        ("the clone has it checked out", "git could not delete it"),
    ] {
        let mut farm = if why == "a commit is nowhere else" {
            TriageFarm::stopped().await
        } else {
            TriageFarm::drafted(json!({})).await
        };
        let head = farm.head_commit();
        let (_git, go) = farm.cut_off_in_its_removal(TriageFarm::clicked).await;
        std::fs::write(go, "").unwrap();
        wait_for(|| farm.worktrees() == 0).await;
        let clone = farm.clone.path();
        if why == "the remote is gone" {
            git(clone, &["remote", "set-url", "origin", "/nowhere"]);
        } else if why == "the clone has it checked out" {
            git(clone, &["checkout", "-q", BRANCH]);
        }

        let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

        let notice = farm.inbox_of(1).await.remove(0);
        assert_eq!(notice["reason"], "branch left", "{notice}");
        assert_eq!(notice["workItem"], TRIAGED);
        assert_eq!(notice["actions"], json!(["dismiss"]));
        let body = notice["body"].as_str().unwrap();
        assert!(body.contains(BRANCH) && body.contains(names), "{body}");
        let dismiss = format!("/api/inbox/{}/dismiss", notice["id"]);
        let answer = send(reqwest::Method::POST, &farm.host, &dismiss, &json!({})).await;
        assert_eq!(answer.0, 200);

        farm.polled(&facts(&[], &["kurokeita"])).await;

        farm.inbox_of(0).await;
        assert_eq!(git(farm.clone.path(), &["rev-parse", BRANCH]), head);
    }
}

#[tokio::test]
async fn a_cut_off_teardown_leaves_the_branch_to_a_later_run_and_to_a_teardown_script() {
    for later in ["a run", "a script"] {
        let mut farm = TriageFarm::drafted(json!({})).await;
        // It ends before it deletes anything.
        drop(farm.cut_off_in_its_removal(TriageFarm::clicked).await);
        let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
        farm.teardown_notice().await;

        if later == "a run" {
            farm.work_again().await;
            std::fs::remove_dir_all(farm.worktree()).unwrap();
        } else {
            let clone = farm.clone.path().display();
            let remove = format!("git -C '{clone}' worktree remove \"$PWD\"");
            assert_eq!(farm.save_settings(teardown_script(&remove)).await.0, 200);
            farm.clicked().await;
            wait_for(|| !farm.worktree().exists()).await;
        }

        farm.until_no_branch_is_looked_at().await;
        assert!(farm.has_branch(BRANCH), "{later}");
        let snapshot = snapshot_until(&farm.host, |_| true).await;
        let mut inbox = snapshot["inbox"].as_array().unwrap().iter();
        assert!(inbox.all(|n| n["reason"] != "branch left"), "{snapshot}");
    }
}

#[tokio::test]
async fn a_branch_stays_when_the_dev_deletes_the_worktree_of_a_teardown_that_failed() {
    let farm = TriageFarm::drafted(json!({})).await;
    farm.before_each_removal("exit 1");
    farm.clicked().await;
    farm.teardown_notice().await;
    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    std::fs::remove_dir_all(farm.worktree()).unwrap();

    farm.inbox_of(0).await;
    farm.until_no_branch_is_looked_at().await;
    assert!(farm.has_branch(BRANCH));
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn a_run_after_a_failed_teardown_sets_its_worktree_up_again() {
    let farm = TriageFarm::stopped().await;
    let entries = json!({
        "worktreeSetup": script_running(SETUP),
        "worktreeTeardown": script_running("exit 1"),
    });
    assert_eq!(farm.save_settings(entries).await.0, 200);
    assert_eq!(farm.tear_down().await.0, 200);
    farm.teardown_notice().await;

    let run = farm.work_again().await;

    assert_eq!(run["stages"][0]["stage"], "setup");
    assert_eq!(farm.setups().len(), 2);
}

#[tokio::test]
async fn a_teardown_skill_runs_unasked_on_a_farmhand_of_the_doing_group() {
    let skill = json!({"worktreeTeardown": {"kind": "skill", "name": SETUP_SKILL}});
    let farm = TriageFarm::drafted(skill).await;
    let clone = farm.clone.path().display().to_string();
    let go = farm.fake_file("go");
    let remove = format!("git -C '{clone}' worktree remove \"$PWD\"");

    farm.squash_merge(json!({"teardown": {"until": go, "run": remove}}));

    farm.until_run_is_at("running", "teardown").await;
    let busy = busy_farmhands(&farm.host).await;
    assert_eq!(busy.as_array().unwrap().len(), 1, "{busy}");
    assert_eq!(busy[0]["workItem"], TRIAGED);
    wait_for(|| farm.prompts().len() == 6).await;
    let agent = &farm.host.calls("claude")[5];
    assert_eq!(option_value(agent, "--model"), Some("sonnet"));
    assert!(is_denied(agent, &format!("git push origin {BRANCH}")));
    let prompt = &farm.prompts()[5];
    let opening = format!("/{SETUP_SKILL} Tear down this worktree");
    assert!(prompt.starts_with(&opening), "{prompt}");
    let worktree = farm.worktree();
    assert!(prompt.contains(&*worktree.to_string_lossy()), "{prompt}");
    assert!(prompt.contains(&clone), "{prompt}");

    std::fs::write(farm.fake_file("go"), "").unwrap();
    wait_for(|| !farm.worktree().exists()).await;
    farm.until_run_is_at("finished", "summary").await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    farm.inbox_of(0).await;
}

impl TriageFarm {
    async fn get(&self, path: &str) -> Value {
        let (status, body) = send(reqwest::Method::GET, &self.host, path, &json!({})).await;
        assert_eq!(status, 200, "{body}");
        body
    }

    async fn delete_transcripts(&self) -> (u16, Value) {
        let path = format!("/api/projects/1/work-items/{TRIAGED}/delete-transcripts");
        send(reqwest::Method::POST, &self.host, &path, &json!({})).await
    }
}

#[tokio::test]
async fn the_transcripts_of_finished_runs_go_and_their_outcomes_and_runs_stay() {
    let farm = TriageFarm::stopped().await;
    farm.work_again().await;
    let logs = |run: u64| {
        let files = std::fs::read_dir(farm.data.path().join(format!("runs/{run}"))).unwrap();
        let files = files.map(|file| file.unwrap());
        files
            .filter(|file| file.path().extension().is_some_and(|end| end == "jsonl"))
            .map(|file| file.metadata().unwrap().len())
            .collect::<Vec<_>>()
    };
    let bytes: u64 = logs(1).iter().chain(&logs(2)).sum();
    let before = poll_until(&farm.host, |_| true).await["runs"][TRIAGED.to_string()].clone();
    let size = format!("/api/projects/1/work-items/{TRIAGED}/transcripts");
    assert_eq!(farm.get(&size).await, json!({"runs": 2, "bytes": bytes}));

    let (status, body) = farm.delete_transcripts().await;

    assert_eq!(status, 200, "{body}");
    assert_eq!((logs(1), logs(2)), (vec![], vec![]));
    assert!(farm.run_file("agent-2.outcome.json").exists());
    assert_eq!(transcript(&farm.host).await.0, 410);
    assert_eq!(farm.get(&size).await, json!({"runs": 0, "bytes": 0}));
    let mut after = poll_until(&farm.host, |_| true).await["runs"][TRIAGED.to_string()].clone();
    for (after, before) in after
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(before.as_array().unwrap())
    {
        assert_eq!(after["lastEventAt"], Value::Null);
        after["lastEventAt"] = before["lastEventAt"].clone();
    }
    assert_eq!(after, before, "the runs stay listed as they were");

    let never_started = {
        let db = farm.db();
        let again = "INSERT INTO agents (run_id, stage, session_id)
            SELECT run_id, stage, session_id FROM agents WHERE id = 1";
        db.execute(again, []).unwrap();
        db.last_insert_rowid()
    };
    let url = format!("{}/api/agents/{never_started}/transcript", farm.host.base);
    let after_a_deleted_one = reqwest::get(url).await.unwrap();
    assert_eq!(after_a_deleted_one.status(), 410);
}

#[tokio::test]
async fn transcripts_stay_while_a_run_or_a_second_setup_of_the_work_item_is_not_over() {
    let farm = TriageFarm::stopped().await;
    let log = farm.run_file("agent-2.jsonl");
    let refused = async || {
        let (status, body) = farm.delete_transcripts().await;
        assert_eq!(status, 409, "{body}");
        assert!(log.exists());
    };
    let hold = farm.worktree().join("hold");
    farm.host.script(&TriageFarm::held_scenario(
        json!({"verify": {"until": "/never"}}),
    ));
    assert_eq!(farm.work().await.0, 200);
    refused().await;
    assert_eq!(farm.command_of(2, "pause", &json!({})).await.0, 200);
    refused().await;
    assert_eq!(farm.command_of(2, "stop", &json!({})).await.0, 200);
    let held = json!({"worktreeSetup": script_running(&held_setup())});
    assert_eq!(farm.save_settings(held).await.0, 200);
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    farm.host.script(&TriageFarm::held_scenario(json!({})));
    farm.work_again().await;
    std::fs::write(&hold, "").unwrap();
    assert_eq!(farm.command_of(3, "setup", &json!({})).await.0, 200);
    refused().await;

    std::fs::remove_file(hold).unwrap();
    farm.until_run_is_at("finished", "summary").await;
    assert_eq!(farm.delete_transcripts().await.0, 200);
    assert!(!log.exists());
}

async fn remove(host: &Host, project: i64) -> (u16, Value) {
    let path = format!("/api/projects/{project}/remove");
    send(reqwest::Method::POST, host, &path, &json!({})).await
}

impl TriageFarm {
    async fn removal_is_blocked_by(&self, reasons: &[&str]) {
        let shown = |poll: &Value| poll["removalBlockers"] == json!(reasons);
        poll_until(&self.host, shown).await;
        let (status, body) = remove(&self.host, 1).await;
        assert_eq!(status, 409, "{body}");
        for reason in reasons {
            assert!(body["error"].as_str().unwrap().contains(reason), "{body}");
        }
    }

    fn worktree_reason(&self, number: u64, folder: &Path) -> String {
        format!("#{number} still has a worktree in {}", folder.display())
    }

    fn db(&self) -> rusqlite::Connection {
        rusqlite::Connection::open(self.data.path().join("agents_farm.sqlite")).unwrap()
    }

    /// For a project whose only run has the same id.
    fn row_counts(&self, id: i64) -> Vec<i64> {
        let of_project =
            ["runs", "inbox", "plots", "merges", "filters"].map(|table| (table, "project_id"));
        let of_run = ["agents", "feedback"].map(|table| (table, "run_id"));
        let count = |(table, column): &(&str, &str)| {
            let sql = format!("SELECT count(*) FROM {table} WHERE {column} = {id}");
            self.db().query_row(&sql, [], |r| r.get(0)).unwrap()
        };
        of_project.iter().chain(&of_run).map(count).collect()
    }

    async fn triaged_twice() -> TriageFarm {
        let farm = TriageFarm::claimed(json!({"result": done()})).await;
        for _ in 0..2 {
            assert_eq!(farm.plant().await.0, 200);
            farm.until("needs-info", false).await;
        }
        farm
    }
}

impl Host {
    /// From here on each call of `fake` adds a line to the file `held` and waits for the file `go`.
    fn hold(&self, fake: &str) {
        let fakes = self.fakes.path();
        let real = real_fake(fake);
        let script = format!(
            "#!/bin/sh\ncd '{}'\necho \"$*\" >> held\nwhile ! test -f go; do sleep 0.02; done\nexec '{}' \"$@\"\n",
            fakes.display(),
            real.display()
        );
        self.replace(fake, &script);
    }

    /// The next call of `fake` with `write` in it goes through and never ends.
    fn hang_after(&self, fake: &str, write: &str) {
        let real = real_fake(fake);
        let script = format!(
            "#!/bin/sh\n'{}' \"$@\"\ncode=$?\ncase \"$*\" in *'{write}'*) exec sleep 60;; esac\nexit $code\n",
            real.display()
        );
        self.replace(fake, &script);
    }

    fn replace(&self, fake: &str, script: &str) {
        let fakes = self.fakes.path();
        let next = fakes.join("next-fake");
        std::fs::write(&next, script).unwrap();
        let runnable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(&next, runnable).unwrap();
        std::fs::rename(next, fakes.join(fake)).unwrap();
    }

    fn held_calls(&self) -> String {
        std::fs::read_to_string(self.fakes.path().join("held")).unwrap_or_default()
    }

    fn let_go(&self) {
        std::fs::write(self.fakes.path().join("go"), "").unwrap();
    }
}

#[tokio::test]
async fn an_unfinished_run_and_a_worktree_on_disk_each_block_a_removal() {
    let farm = TriageFarm::held(json!({"verify": {"until": "/never"}})).await;
    let run = format!("#{TRIAGED} has an unfinished run");
    assert_eq!(farm.work().await.0, 200);
    let worktree = farm.worktree_reason(TRIAGED, &farm.worktree());

    farm.removal_is_blocked_by(&[&run, &worktree]).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.removal_is_blocked_by(&[&run, &worktree]).await;
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    farm.removal_is_blocked_by(&[&worktree]).await;

    let (clone, data) = (farm.clone.path(), farm.data.path());
    let left_by_a_triage = worktree_in(clone, data, "triage", (7, "acme-old"));
    std::fs::create_dir(&left_by_a_triage).unwrap();
    // The folder of project 11.
    let name = left_by_a_triage.file_name().unwrap().to_str().unwrap();
    let of_another = name.replace("-1-acme-old", "-11-acme-other");
    std::fs::create_dir(left_by_a_triage.with_file_name(of_another)).unwrap();
    let left = farm.worktree_reason(7, &left_by_a_triage);
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    farm.removal_is_blocked_by(&[&left]).await;

    std::fs::remove_dir(left_by_a_triage).unwrap();
    poll_until(&farm.host, |poll| poll["removalBlockers"] == json!([])).await;
    let (status, body) = remove(&farm.host, 1).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(projects(&farm.host).await, json!([]));
    assert!(farm.has_branch(BRANCH), "the clone stays as it is");
    assert_eq!(remove(&farm.host, 1).await.0, 404);
}

#[tokio::test]
async fn an_unfinished_run_under_an_earlier_tracker_url_blocks_a_removal_too() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    assert_eq!(farm.plant().await.0, 200);
    let clone = farm.clone.path();
    let url = "https://github.com/acme/widgets";
    git(clone, &["remote", "set-url", "origin", url]);
    assert_eq!(edit_project(&farm.host, 1, clone, url).await.0, 200);

    let (status, body) = remove(&farm.host, 1).await;

    assert_eq!(status, 409, "{body}");
    let run =
        format!("#{TRIAGED} has an unfinished run under https://github.com/kurokeita/agents_farm");
    assert!(body["error"].as_str().unwrap().contains(&run), "{body}");
}

#[tokio::test]
async fn a_removal_is_refused_while_a_move_or_a_run_start_is_on_its_way() {
    let farm = TriageFarm::held(json!({})).await;
    let moving = [format!("#{TRIAGED} is being moved")];
    let starting = [
        format!("a run on #{TRIAGED} is starting"),
        format!("#{TRIAGED} has an unfinished run"),
    ];
    let blocks = async |reasons: &[String]| {
        let reasons: Vec<&str> = reasons.iter().map(String::as_str).collect();
        farm.removal_is_blocked_by(&reasons).await;
        farm.host.let_go();
    };

    farm.host.hold("gh");
    let ((status, body), ()) = tokio::join!(farm.move_to("send-back"), blocks(&moving));
    assert_eq!(status, 200, "{body}");
    std::fs::remove_file(farm.host.fakes.path().join("go")).unwrap();
    let ((status, body), ()) = tokio::join!(farm.work(), blocks(&starting));
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn a_removal_is_refused_while_a_second_setup_or_a_teardown_is_at_work() {
    let farm = TriageFarm::with_setup("script", &held_setup(), json!({})).await;
    let wait = "while test -f hold; do sleep 0.02; done";
    let entries = json!({"worktreeSetup": script_running(&held_setup()),
        "worktreeTeardown": script_running(wait)});
    assert_eq!(farm.save_settings(entries).await.0, 200);
    farm.work_again().await;
    let worktree = farm.worktree_reason(TRIAGED, &farm.worktree());
    let hold = farm.worktree().join("hold");
    std::fs::write(&hold, "").unwrap();

    assert_eq!(farm.command("setup", &json!({})).await.0, 200);
    let doing = format!("the worktree of #{TRIAGED} is being set up again");
    farm.removal_is_blocked_by(&[&doing, &worktree]).await;
    std::fs::remove_file(&hold).unwrap();
    farm.until_run_is_at("finished", "summary").await;

    std::fs::write(&hold, "").unwrap();
    assert_eq!(farm.tear_down().await.0, 200);
    let doing = format!("the worktree of #{TRIAGED} is being torn down");
    farm.removal_is_blocked_by(&[&doing, &worktree]).await;
}

#[tokio::test]
async fn a_removed_project_leaves_another_alone_and_comes_back_as_a_new_one() {
    let seed = facts(&["needs-info"], &["kurokeita"]);
    let scenario = with_widgets_too(triage_scenario(seed, &[], json!({"result": done()})));
    let farm = TriageFarm::start(&scenario).await;
    let clone = farm.clone.path();
    let origin = |url: &str| git(clone, &["remote", "set-url", "origin", url]);
    let url = "https://github.com/acme/widgets";
    origin(url);
    assert_eq!(add_project(&farm.host, clone, url).await.0, 200);
    origin(farm.remote.path().to_str().unwrap());
    for project in [1, 2] {
        let path = format!("/api/projects/{project}/work-items/{TRIAGED}/triage");
        let (status, body) = send(reqwest::Method::POST, &farm.host, &path, &run_settings()).await;
        assert_eq!(status, 200, "{body}");
        let id = project.to_string();
        snapshot_until(&farm.host, |s| {
            s["farm"]["polls"][&id]["runs"][TRIAGED.to_string()][0]["state"] == "finished"
        })
        .await;
    }
    farm.db()
        .execute_batch(
            "INSERT INTO merges VALUES (1, 'a', 41, '[]', 0), (2, 'b', 41, '[]', 0);
            INSERT INTO feedback (run_id, text) VALUES (1, 'a'), (2, 'b');",
        )
        .unwrap();
    let filter = json!({"tags": ["bug"], "match": "or", "id": ""});
    for project in [1, 2] {
        let saved = save_filter(&farm.host, project, "seed-bag", &filter).await;
        assert_eq!(saved, 200);
    }
    let prefix = json!({"tabTitlePrefix": "Mine"});
    let saved = send(
        reqwest::Method::PUT,
        &farm.host,
        "/api/tab-title-prefix",
        &prefix,
    )
    .await;
    assert_eq!(saved.0, 200);
    farm.host.script(&json!({}));
    farm.inbox_of(2).await;
    let log = std::fs::metadata(farm.run_file("agent-1.jsonl")).unwrap();
    let size = json!({"runs": 1, "bytes": log.len()});
    assert_eq!(farm.get("/api/projects/1/transcripts").await, size);
    let of_the_clone = || git(clone, &["for-each-ref"]) + &git(clone, &["status", "--porcelain"]);
    let (clone_before, theirs_before) = (of_the_clone(), farm.row_counts(2));
    assert!(farm.row_counts(1).iter().all(|count| *count > 0));

    let (status, body) = remove(&farm.host, 1).await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(farm.row_counts(1), [0; 7]);
    assert_eq!(farm.row_counts(2), theirs_before);
    assert!(!farm.data.path().join("runs/1").exists());
    assert!(farm.data.path().join("runs/2/agent-2.jsonl").exists());
    let left = snapshot_until(&farm.host, |_| true).await;
    let polls = left["farm"]["polls"].as_object().unwrap();
    assert_eq!(polls.keys().collect::<Vec<_>>(), ["2"]);
    assert_eq!(left["filters"], json!({"2": {"seed-bag": filter}}));
    assert_eq!(farm.inbox_of(1).await[0]["project"], 2);
    assert_eq!(of_the_clone(), clone_before);

    assert_eq!(remove(&farm.host, 2).await.0, 200);
    let farm = farm.restarted(scenario);
    let empty = snapshot_until(&farm.host, |_| true).await;
    assert_eq!(empty["farm"]["projects"], json!([]));
    assert_eq!(empty["tabTitlePrefix"], "Mine");
    let clone = farm.clone.path();
    let url = "https://github.com/kurokeita/agents_farm";
    git(clone, &["remote", "set-url", "origin", url]);
    let (status, added) = add_project(&farm.host, clone, url).await;
    assert_eq!(
        (status, &added["project"]["id"]),
        (200, &3.into()),
        "{added}"
    );
    let poll = poll_until(&farm.host, |p| p["status"] == "ok").await;
    assert_eq!(poll["runs"], json!({}));
    assert_eq!(poll["plots"], json!([null]));
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn a_poll_and_an_edit_that_outlast_the_removal_bring_nothing_back() {
    let farm = TriageFarm::claimed(json!({})).await;
    farm.host.hold("gh");
    wait_for(|| farm.host.held_calls().contains("operationName=Issues")).await;

    let removal = async {
        wait_for(|| farm.host.held_calls().contains("repo view")).await;
        let (status, body) = remove(&farm.host, 1).await;
        assert_eq!(status, 200, "{body}");
        farm.host.script(&json!({}));
        farm.host.let_go();
    };
    let ((status, body), ()) = tokio::join!(farm.save_settings(json!({})), removal);

    assert_eq!(status, 409, "{body}");
    tokio::time::sleep(Duration::from_millis(300)).await;
    let polls = farm
        .host
        .held_calls()
        .matches("operationName=Issues")
        .count();
    assert_eq!(polls, 1, "one poll was reading, and none came after it");
    let snapshot = snapshot_until(&farm.host, |_| true).await;
    assert_eq!(snapshot["farm"]["projects"], json!([]));
    assert_eq!(snapshot["farm"]["polls"], json!({}));
    assert_eq!(snapshot["inbox"], json!([]));
}

#[tokio::test]
async fn a_run_folder_that_cannot_be_deleted_keeps_the_project_until_the_next_try() {
    let farm = TriageFarm::triaged_twice().await;
    let folder = farm.data.path().canonicalize().unwrap().join("runs/2");
    let allow = |mode| {
        let mode = std::os::unix::fs::PermissionsExt::from_mode(mode);
        std::fs::set_permissions(&folder, mode).unwrap();
    };
    allow(0o555);

    let (status, body) = remove(&farm.host, 1).await;

    allow(0o755);
    assert_eq!(status, 500, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains(folder.to_str().unwrap()), "{error}");
    let poll = poll_until(&farm.host, |_| true).await;
    let runs = poll["runs"][TRIAGED.to_string()].as_array().unwrap();
    assert_eq!(runs.len(), 2, "no row is gone");

    assert_eq!(remove(&farm.host, 1).await.0, 200);
    assert!(!folder.exists());
    assert_eq!(projects(&farm.host).await, json!([]));
}

#[tokio::test]
async fn a_project_takes_no_command_once_its_removal_has_begun() {
    let farm = TriageFarm::triaged_twice().await;
    let runs = farm.data.path().join("runs");
    for file in 0..20_000 {
        std::fs::write(runs.join(format!("2/{file}")), "").unwrap();
    }
    let commands = async {
        // The folders go one by one, so the second one is still being deleted.
        wait_for(|| !runs.join("1").exists()).await;
        tokio::join!(
            farm.plant(),
            farm.move_to("ready-for-agent"),
            farm.delete_transcripts(),
            remove(&farm.host, 1),
            refresh_project(&farm.host),
        )
    };

    let ((status, body), answers) = tokio::join!(remove(&farm.host, 1), commands);

    assert_eq!(status, 200, "{body}");
    let refused = (409, json!({"error": "This project is being removed"}));
    let (planted, moved, deleted, removed, polled) = answers;
    assert_eq!(
        [planted, moved, deleted, removed, polled],
        [(); 5].map(|()| refused.clone())
    );
}

#[tokio::test]
async fn a_port_that_stays_in_use_raises_no_notice_for_a_removed_project() {
    let farm = TriageFarm::drafted(json!({})).await;
    let port = farm
        .db()
        .query_row("SELECT port FROM runs", [], |r| r.get(0));
    let port: u16 = port.unwrap();
    let _app = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    assert_eq!(farm.tear_down().await.0, 200);
    poll_until(&farm.host, |poll| poll["removalBlockers"] == json!([])).await;

    assert_eq!(remove(&farm.host, 1).await.0, 200);

    tokio::time::sleep(GRACE + Duration::from_millis(500)).await;
    farm.inbox_of(0).await;
}

/// The factory's tables from before ids were kept for good, with the columns in the order in which
/// later versions added them. `port` and `place` are still missing.
const OLD_TABLES: &str = "
    CREATE TABLE runs (
        id INTEGER PRIMARY KEY,
        project_id INTEGER NOT NULL,
        work_item INTEGER NOT NULL,
        stage TEXT NOT NULL,
        state TEXT NOT NULL,
        claimed INTEGER NOT NULL
    );
    CREATE UNIQUE INDEX one_unfinished_run
        ON runs (project_id, work_item) WHERE state NOT IN ('stopped', 'finished');
    CREATE TABLE agents (
        id INTEGER PRIMARY KEY,
        run_id INTEGER NOT NULL,
        stage TEXT NOT NULL,
        session_id TEXT NOT NULL,
        pid INTEGER,
        pid_started TEXT
    );
    CREATE INDEX agents_by_run ON agents (run_id);
    CREATE TABLE projects (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL,
        tracker TEXT NOT NULL,
        tracker_url TEXT NOT NULL,
        clone_path TEXT NOT NULL,
        repo_url TEXT NOT NULL
    );
    ALTER TABLE agents ADD COLUMN farmhand INTEGER;
    ALTER TABLE runs ADD COLUMN tracker_url TEXT;
    ALTER TABLE agents ADD COLUMN asking INTEGER;
    ALTER TABLE agents ADD COLUMN interrupted INTEGER;
    ALTER TABLE agents ADD COLUMN unread_prompt TEXT;
    ALTER TABLE runs ADD COLUMN branch TEXT;
    ALTER TABLE runs ADD COLUMN settings TEXT;
    ALTER TABLE runs ADD COLUMN planted INTEGER;
    ALTER TABLE runs ADD COLUMN clone_path TEXT;
    ALTER TABLE runs ADD COLUMN repo_url TEXT;
    ALTER TABLE projects ADD COLUMN settings TEXT;
    ALTER TABLE projects ADD COLUMN scope TEXT;
    ALTER TABLE runs ADD COLUMN run_settings TEXT;
    CREATE TABLE inbox (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        kind TEXT NOT NULL,
        project_id INTEGER NOT NULL,
        work_item INTEGER,
        run_id INTEGER,
        stage TEXT,
        agent_id INTEGER,
        created_at INTEGER NOT NULL,
        title TEXT NOT NULL,
        body TEXT NOT NULL,
        options TEXT,
        multi_select INTEGER,
        request_id TEXT,
        reason TEXT
    );
    INSERT INTO inbox VALUES
        (6, 'notice', 2, 41, 3, 'triage', NULL, 1, 'Run finished', 'Fine.', NULL, NULL, NULL, 'run finished');
    INSERT INTO projects VALUES
        (2, 'Widgets', 'github', 'https://github.com/acme/widgets', '/w', 'https://github.com/acme/widgets', '{}', '{}'),
        (5, 'Gadgets', 'github', 'https://github.com/acme/gadgets', '/g', 'https://github.com/acme/gadgets', NULL, NULL);
    INSERT INTO runs VALUES
        (3, 2, 41, 'triage', 'finished', 1, 'https://github.com/acme/widgets', NULL, '{}', 1, '/w', 'https://github.com/acme/widgets', '{}'),
        (9, 5, 7, 'verify', 'stopped', 0, 'https://github.com/acme/gadgets', 'feat/7-x', '{}', 0, '/g', 'https://github.com/acme/gadgets', NULL);
    INSERT INTO agents VALUES
        (4, 3, 'triage', 'first', 11, 'monday', 3, NULL, NULL, NULL),
        (12, 9, 'verify', 'second', NULL, NULL, NULL, 1, 1, 'Look.');";

type Rows = Vec<Vec<(String, rusqlite::types::Value)>>;

fn rows_of(db: &rusqlite::Connection, table: &str) -> Rows {
    let sql = format!("SELECT * FROM {table} ORDER BY id");
    let mut rows = db.prepare(&sql).unwrap();
    let names: Vec<String> = rows.column_names().map(String::from).collect();
    let row = |r: &rusqlite::Row| {
        let named = names.iter().enumerate();
        named.map(|(at, n)| Ok((n.clone(), r.get(at)?))).collect()
    };
    rows.query_map([], row)
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

#[tokio::test]
async fn a_file_from_before_ids_were_kept_for_good_keeps_every_row_and_is_changed_once() {
    const TABLES: [&str; 4] = ["projects", "runs", "agents", "inbox"];
    let data = tempfile::tempdir().unwrap();
    let open = || rusqlite::Connection::open(data.path().join("agents_farm.sqlite")).unwrap();
    open().execute_batch(OLD_TABLES).unwrap();
    let before = TABLES.map(|table| rows_of(&open(), table));

    let host = Host::start(data.path());
    let snapshot = snapshot_until(&host, |_| true).await;
    drop(host);

    let names = snapshot["farm"]["projects"].as_array().unwrap().iter();
    let names: Vec<_> = names.map(|p| (&p["id"], &p["name"])).collect();
    let [widgets, gadgets] = ["Widgets", "Gadgets"].map(Value::from);
    assert_eq!(names, [(&2.into(), &widgets), (&5.into(), &gadgets)]);
    assert_eq!(snapshot["farm"]["polls"]["5"]["runs"]["7"][0]["id"], 9);
    // The host has no scenario, so a poll that failed before the host ended left its own notice.
    let poll_failed = rusqlite::types::Value::Text("poll failed".into());
    let poll_failed = ("reason".to_string(), poll_failed);
    for (table, before) in TABLES.into_iter().zip(before) {
        let mut after = rows_of(&open(), table);
        after.retain(|row| !row.contains(&poll_failed));
        assert_eq!(after.len(), before.len());
        for (after, before) in after.iter().zip(&before) {
            assert_eq!(after[..before.len()], before[..], "{table}");
        }
    }

    let version = || -> i64 {
        let sql = "PRAGMA schema_version";
        open().query_row(sql, [], |r| r.get(0)).unwrap()
    };
    let changed_once = version();
    let indexes = "SELECT count(*) FROM sqlite_schema
        WHERE name IN ('agents_by_run', 'one_unfinished_run_per_tracker')";
    let indexes: i64 = open().query_row(indexes, [], |r| r.get(0)).unwrap();
    assert_eq!(indexes, 2);
    drop(Host::start(data.path()));
    assert_eq!(version(), changed_once);

    open().execute("DELETE FROM projects", []).unwrap();
    let host = Host::start_with(data.path(), auth_scenario(0, 0));
    let clone = clone_with_origin(Some("https://github.com/acme/widgets.git"));
    let (_, added) = add_project(&host, clone.path(), "https://github.com/acme/widgets").await;
    assert_eq!(added["project"]["id"], 6, "{added}");
}

impl TriageFarm {
    /// The one Notice of a run that a restart paused, which offers `go_on` and Stop.
    async fn restart_notice(&self, stage: &str, go_on: &str) -> Value {
        let notice = self.inbox_of(1).await.remove(0);
        assert_eq!(notice["reason"], "interrupted by a restart", "{notice}");
        assert_eq!(notice["stage"], stage);
        assert_eq!(notice["actions"], json!([go_on, "stop"]));
        self.until_run_is_at("paused", stage).await;
        assert_eq!(busy_farmhands(&self.host).await, json!([]));
        notice
    }

    /// The latest agent, and its children, all of them alive.
    async fn stuck_agent(&self) -> Vec<Value> {
        wait_for(|| self.host.calls("child").len() == 2).await;
        let children = self.host.calls("child").into_iter();
        let mut pids: Vec<_> = children.map(|c| c["child"].clone()).collect();
        pids.push(self.host.calls("claude").last().unwrap()["pid"].clone());
        self.until_stored(pids.last().unwrap()).await;
        assert!(pids.iter().all(is_alive));
        pids
    }

    /// The process runs before the factory has its id, and a restart in between cannot find it.
    async fn until_stored(&self, pid: &Value) {
        let stored = "SELECT EXISTS (SELECT 1 FROM agents WHERE pid = ?1)";
        let db = self.db();
        wait_for(|| db.query_row(stored, [pid.as_i64()], |r| r.get(0)).unwrap()).await;
    }

    fn session(&self, agent: usize) -> String {
        let agent = &self.host.calls("claude")[agent];
        let new = option_value(agent, "--session-id");
        new.or(option_value(agent, "--resume")).unwrap().into()
    }
}

#[tokio::test]
async fn a_restart_ends_the_agent_at_work_and_pauses_its_run_for_a_fresh_one() {
    let farm = TriageFarm::held(json!({"implement": {"stuck": true, "children": true}})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    let pids = farm.stuck_agent().await;
    let session = farm.session(1);

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    let first = snapshot_until(&farm.host, |_| true).await;
    let run = &first["farm"]["polls"]["1"]["runs"][TRIAGED.to_string()][0];
    assert_eq!(run["state"], "paused", "in the very first answer: {first}");
    wait_for(|| !pids.iter().any(is_alive)).await;
    farm.restart_notice("implement", "retry").await;
    farm.until("working", true).await;
    let transcript = farm.get("/api/agents/2/transcript").await;
    let events = transcript["events"].as_array().unwrap();
    assert!(events.len() > 2, "what it did stays: {transcript}");
    let end = &events.last().unwrap()["event"]["outcome"];
    assert_eq!(end["status"], "failed", "{end}");
    assert!(farm.host.calls("claude").is_empty(), "nothing goes on");

    assert_eq!(farm.command("retry", &json!({})).await.0, 200);

    farm.until_run_is("finished").await;
    assert_ne!(farm.session(0), session);
    let prompt = farm.prompts().remove(0);
    assert!(prompt.contains("This is a retry"), "{prompt}");
    assert!(prompt.contains("restart"), "{prompt}");
    let notices = farm.inbox_of(1).await;
    assert_eq!(notices[0]["reason"], "run finished");
}

impl TriageFarm {
    /// A run without reviewers whose agent of `stage` left this report and never ended.
    async fn left_a_report(stage: &str, status: &str, summary: &str) -> TriageFarm {
        let farm = TriageFarm::held(json!({stage: {"stuck": true}})).await;
        assert_eq!(farm.work().await.0, 200);
        let agent = STAGES.iter().position(|s| *s == stage).unwrap() as i64 + 1;
        farm.until_agent_spoke(agent).await;
        let report = json!({"status": status, "summary": summary}).to_string();
        std::fs::write(farm.run_file(&format!("agent-{agent}.report.json")), report).unwrap();
        farm
    }
}

#[tokio::test]
async fn a_stage_that_got_done_while_the_factory_was_down_is_kept_and_continue_starts_the_next() {
    let farm = TriageFarm::left_a_report("implement", "done", "Built it.").await;
    let scenario = || {
        let stages = json!({"triage": {"until": "/never"}});
        beside(TriageFarm::held_scenario(stages), 100..101)
    };

    let farm = farm.restarted(scenario());

    let notice = farm.restart_notice("simplify", "continue").await;
    // A second kill, between the step to the next stage and the pause.
    let undo_the_pause = "UPDATE runs SET state = 'running'; DELETE FROM inbox;
         UPDATE agents SET unread_prompt = NULL;";
    farm.db().execute_batch(undo_the_pause).unwrap();
    let farm = farm.restarted(scenario());
    let again = farm.restart_notice("simplify", "continue").await;
    assert_eq!(again["body"], notice["body"]);
    assert!(farm.host.calls("claude").is_empty());

    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(1).await;
    assert_eq!(farm.command("continue", &json!({})).await.0, 200);
    farm.until_run_is("waiting").await;
    farm.stop_run(2).await;

    farm.until_run_is("finished").await;
    let prompt = farm.prompts().remove(1);
    assert!(prompt.contains("You are the simplify agent"), "{prompt}");
    assert!(prompt.contains("Built it."), "{prompt}");
    assert!(!prompt.contains("This is a retry"), "{prompt}");
    assert!(farm.prompts_of("implement").is_empty());
}

#[tokio::test]
async fn a_last_stage_that_got_done_while_the_factory_was_down_finishes_its_run() {
    let farm = TriageFarm::left_a_report("summary", "done", "All of it.").await;

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    farm.until_run_is("finished").await;
    let notice = farm.inbox_of(1).await.remove(0);
    assert_eq!(notice["reason"], "run finished");
    assert_eq!(notice["body"], "All of it.");
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    assert!(farm.host.calls("claude").is_empty());
}

#[tokio::test]
async fn a_report_of_a_failure_from_while_the_factory_was_down_pauses_with_its_own_notice() {
    for status in ["failed", "blocked"] {
        let farm = TriageFarm::left_a_report("implement", status, "No access.").await;
        let scenario = || TriageFarm::held_scenario(json!({}));

        let farm = farm.restarted(scenario());

        let notice = farm.inbox_of(1).await.remove(0);
        assert_eq!(
            (&notice["reason"], &notice["body"]),
            (&json!(status), &json!("No access."))
        );
        assert_eq!(notice["actions"], json!(["retry", "stop"]));
        farm.until_run_is_at("paused", "implement").await;
        // A second kill, in the middle of a Stop.
        let stopping = "UPDATE runs SET state = 'running'";
        farm.db().execute_batch(stopping).unwrap();
        let farm = farm.restarted(scenario());
        farm.until_run_is_at("paused", "implement").await;
        assert_eq!(farm.inbox_of(1).await[0]["body"], "No access.");
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);
        farm.until_run_is("finished").await;
        assert!(farm.prompts()[0].contains(&format!("{status}: No access.")));
    }
}

#[tokio::test]
async fn a_review_cut_off_by_a_restart_keeps_who_was_done_and_retries_only_the_others() {
    let mut first = found(json!([finding("One")]));
    first["stuck"] = false.into();
    let stages = json!({"review": {"stuck": true}, "review-1": first});
    let farm = TriageFarm::held(stages).await;
    assert_eq!(save_limit(&farm.host, json!(2)).await.0, 200);
    farm.work_with_reviewers(4).await;
    let first = farm.run_file("agent-4.outcome.json");
    wait_for(|| first.exists() && farm.prompts_of("review").len() == 3).await;
    let judged = json!({"judge": {"until": "/never"}});

    let farm = farm.restarted(TriageFarm::held_scenario(judged));

    farm.restart_notice("review", "retry").await;
    let agents = farm.latest_run().await["stages"][3]["agents"].clone();
    assert_eq!(agents, json!([4, 5, 6, 7]));
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is_at("running", "judge").await;
    wait_for(|| farm.prompts_of("judge").len() == 1).await;
    let reviewers = farm.prompts_of("review");
    assert_eq!(reviewers.len(), 3);
    assert!(
        !reviewers
            .iter()
            .any(|p| p.contains("You are reviewer 1 of"))
    );
    assert!(farm.prompts_of("judge")[0].contains("One goes wrong."));
}

#[tokio::test]
async fn a_review_whose_reviewers_were_all_done_goes_on_with_the_judge() {
    let farm = TriageFarm::held(json!({"review": {"stuck": true}})).await;
    farm.work_with_reviewers(2).await;
    wait_for(|| farm.prompts_of("review").len() == 2).await;
    // The factory stops right after both have ended.
    for (agent, status) in [(4, "done"), (5, "failed")] {
        let finding = finding(&format!("From {agent}"));
        let outcome = json!({"status": status, "summary": "Looked.", "findings": [finding]});
        let file = farm.run_file(&format!("agent-{agent}.outcome.json"));
        std::fs::write(file, outcome.to_string()).unwrap();
    }
    let judged = json!({"judge": {"until": "/never"}});

    let farm = farm.restarted(TriageFarm::held_scenario(judged));

    farm.restart_notice("judge", "continue").await;
    assert_eq!(farm.command("continue", &json!({})).await.0, 200);
    farm.until_agents_started(1).await;
    assert!(farm.prompts_of("judge")[0].contains("From 4 goes wrong."));
}

#[tokio::test]
async fn a_setup_cut_off_by_a_restart_is_retried_from_the_beginning() {
    let script = format!("{SETUP}; test -f ready && exit; echo $$ > script.pid; sleep 60");
    let farm = TriageFarm::with_setup("script", &script, json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    let pid = farm.pids_in("script.pid", 1).await.remove(0);
    farm.until_stored(&pid).await;

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    farm.restart_notice("setup", "retry").await;
    wait_for(|| !is_alive(&pid)).await;
    std::fs::write(farm.worktree().join("ready"), "").unwrap();
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    assert_eq!(farm.setups().len(), 2);
}

#[tokio::test]
async fn a_repeated_setup_cut_off_by_a_restart_leaves_its_paused_run_as_it_was() {
    let live = || json!({"implement": {"until": "/never"}});
    let farm = TriageFarm::with_setup("script", &held_setup(), live()).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(3).await;
    let session = farm.session(1);
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_run_is_at("paused", "implement").await;
    assert_eq!(farm.feedback("Use S3.", false).await.0, 200);
    std::fs::write(farm.worktree().join("hold"), "").unwrap();
    assert_eq!(farm.command("setup", &json!({})).await.0, 200);
    farm.until_run_is_at("running", "setup").await;
    wait_for(|| farm.setups().len() == 2).await;

    let farm = farm.restarted(TriageFarm::held_scenario(live()));

    let run = farm.until_run_is_at("paused", "implement").await;
    assert_eq!(run["interrupted"], true);
    farm.until_unread(&["Use S3."]).await;
    farm.inbox_of(0).await;
    let ended = farm.get("/api/agents/4/transcript").await;
    let end = &ended["events"].as_array().unwrap().last().unwrap()["event"];
    assert_eq!(end["type"], "stage-end", "{ended}");
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_agents_started(1).await;
    let resumed = &farm.host.calls("claude")[0];
    assert_eq!(option_value(resumed, "--resume"), Some(&*session));
}

#[tokio::test]
async fn a_restart_leaves_the_notice_of_a_paused_run_alone() {
    let farm = TriageFarm::claimed(json!({"result": null})).await;
    farm.plant().await;
    farm.until_paused().await;
    let notices = farm.inbox_of(1).await;
    assert_eq!(farm.feedback("Prefer S3.", false).await.0, 200);

    let seed = facts(&["needs-info"], &["kurokeita"]);
    let farm = farm.restarted(triage_scenario(seed, &[], json!({})));

    farm.until("triaging", true).await;
    farm.until_run_is("paused").await;
    assert_eq!(farm.inbox_of(1).await, notices);
    farm.until_unread(&["Prefer S3."]).await;
}

#[tokio::test]
async fn a_process_id_that_another_program_has_by_now_is_left_alone() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    farm.plant().await;
    farm.until_agent_spoke(1).await;
    let mut other = Command::new("sleep").arg("60").spawn().unwrap();
    let reused = "UPDATE agents SET pid = ?1, pid_started = 'Thu Jan  1 00:00:00 1970'";
    farm.db().execute(reused, [other.id()]).unwrap();

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    farm.restart_notice("triage", "retry").await;
    assert!(is_alive(&other.id().into()));
    other.kill().unwrap();
    other.wait().unwrap();
}

impl TriageFarm {
    /// Run 1 is at implement, whose agent and children never end by themselves.
    async fn stuck() -> (TriageFarm, Sleepers) {
        let farm = TriageFarm::held(json!({"implement": {"stuck": true, "children": true}})).await;
        assert_eq!(farm.work().await.0, 200);
        farm.until_agent_spoke(2).await;
        let pids = Sleepers(farm.stuck_agent().await);
        (farm, pids)
    }

    /// A factory with the fakes of this one, not started yet.
    fn another_factory(&self) -> Command {
        let fakes = self.host.fakes.path();
        let path = std::env::var("PATH").unwrap();
        let mut factory = Command::new(env!("CARGO_BIN_EXE_agents_farm"));
        factory
            .env("PATH", format!("{}:{path}", fakes.display()))
            .env("AGENTS_FARM_FAKE_SCENARIO", fakes.join("scenario.json"))
            .env("AGENTS_FARM_ENV_FILE", fakes.join(".env"))
            .env("AGENTS_FARM_DATA_DIR", self.data.path());
        factory
    }
}

#[tokio::test]
async fn a_second_factory_on_the_same_data_folder_ends_and_touches_nothing() {
    let (farm, pids) = TriageFarm::stuck().await;
    // Its own port is taken as well, so a factory without the lock ends here too.
    let port = farm.host.base.rsplit(':').next().unwrap();

    let second = farm
        .another_factory()
        .env("AGENTS_FARM_PORT", port)
        .output()
        .unwrap();

    let error = String::from_utf8(second.stderr).unwrap();
    assert_eq!(second.status.code(), Some(1), "{error}");
    assert!(error.starts_with("Another factory already runs"), "{error}");
    assert!(pids.0.iter().all(is_alive));
    assert_eq!(farm.latest_run().await["state"], "running");
    farm.inbox_of(0).await;
}

fn copy_of(data: &Path) -> tempfile::TempDir {
    let copy = tempfile::tempdir().unwrap();
    let copied = Command::new("cp")
        .arg("-R")
        .arg(data.join("."))
        .arg(copy.path())
        .status();
    assert!(copied.unwrap().success());
    copy
}

#[tokio::test]
async fn a_factory_on_a_copied_or_an_older_data_folder_kills_no_agent() {
    let (farm, pids) = TriageFarm::stuck().await;
    let copy = copy_of(farm.data.path());

    let other = Host::start_with(copy.path(), TriageFarm::held_scenario(json!({})));

    let first = snapshot_until(&other, |_| true).await;
    assert_eq!(first["inbox"][0]["reason"], "interrupted by a restart");
    assert!(pids.0.iter().all(is_alive), "a copy");

    let forget = "DELETE FROM settings WHERE key = 'host.data_folder'";
    farm.db().execute(forget, []).unwrap();
    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
    farm.restart_notice("implement", "retry").await;
    assert!(pids.0.iter().all(is_alive), "an older one");
}

#[tokio::test]
async fn a_restart_in_another_time_zone_still_ends_the_agent() {
    let (mut farm, pids) = TriageFarm::stuck().await;
    farm.kill_the_factory();

    let child = farm
        .another_factory()
        .env("AGENTS_FARM_PORT", "0")
        .env("TZ", "Pacific/Kiritimati")
        .stdout(Stdio::null())
        .spawn()
        .unwrap();

    farm.host.child = child;
    wait_for(|| !pids.0.iter().any(is_alive)).await;
}

#[tokio::test]
async fn an_outcome_file_that_was_half_written_counts_as_none() {
    let farm = TriageFarm::left_a_report("implement", "done", "Built it.").await;
    let outcome = farm.run_file("agent-2.outcome.json");
    std::fs::write(outcome, "{\"status\":\"do").unwrap();

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    farm.restart_notice("simplify", "continue").await;
    let transcript = farm.get("/api/agents/2/transcript").await;
    let end = &transcript["events"].as_array().unwrap().last().unwrap()["event"];
    assert_eq!(end["outcome"]["summary"], "Built it.", "{end}");
}

#[tokio::test]
async fn a_paused_run_whose_stop_was_cut_off_stays_paused_without_a_notice() {
    let farm = TriageFarm::held(json!({"implement": {"until": "/never"}})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    let session = farm.session(1);
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    farm.until_run_is("paused").await;
    // What Stop stores first.
    let stopping = "UPDATE runs SET state = 'running'";
    farm.db().execute(stopping, []).unwrap();

    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));

    let run = farm.until_run_is_at("paused", "implement").await;
    assert_eq!(run["interrupted"], true);
    farm.inbox_of(0).await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_agents_started(1).await;
    let resumed = &farm.host.calls("claude")[0];
    assert_eq!(option_value(resumed, "--resume"), Some(&*session));
}

/// Ends them all when the test does, a failed one too.
struct Sleepers(Vec<Value>);

impl Drop for Sleepers {
    fn drop(&mut self) {
        for pid in self.0.iter().filter(|pid| is_alive(pid)) {
            let _ = Command::new("kill").arg(pid.to_string()).status();
        }
    }
}

#[tokio::test]
async fn the_app_outlives_the_agent_and_the_script_that_left_it_in_the_background() {
    for ending in ["normal", "stop", "restart"] {
        let leaves_an_app = "sleep 60 >/dev/null 2>&1 & echo $! > app.pid";
        let verify = json!({"app": true, "children": true, "stuck": ending != "normal"});
        let stages = json!({"verify": verify, "implement": {"until": "/never"}});
        let farm = TriageFarm::with_setup("script", leaves_an_app, stages).await;
        assert_eq!(farm.work().await.0, 200);
        wait_for(|| farm.host.calls("child").len() == 2).await;
        let mut apps = Sleepers(farm.pids_in("app.pid", 1).await);
        apps.0.push(farm.host.calls("app")[0]["app"].clone());
        let children = farm.host.calls("child").into_iter();
        let attached = Sleepers(children.map(|c| c["child"].clone()).collect());
        assert!(apps.0.iter().chain(&attached.0).all(is_alive));

        let _farm = match ending {
            "normal" => {
                farm.until_run_is_at("running", "implement").await;
                assert!(attached.0.iter().all(is_alive), "nothing is killed");
                farm
            }
            "stop" => {
                farm.stop_run(1).await;
                wait_for(|| !attached.0.iter().any(is_alive)).await;
                farm
            }
            _ => {
                let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
                farm.restart_notice("verify", "retry").await;
                wait_for(|| !attached.0.iter().any(is_alive)).await;
                farm
            }
        };

        assert!(apps.0.iter().all(is_alive), "{ending}");
    }
}

#[tokio::test]
async fn a_script_that_is_cut_off_takes_its_children_along() {
    for ending in ["stop", "restart"] {
        // The first is in the background, and the script waits for the second.
        let script =
            "(sleep 60 >/dev/null 2>&1 & echo $! > pids); sleep 60 & echo $! >> pids; wait";
        let farm = TriageFarm::with_setup("script", script, json!({})).await;
        assert_eq!(farm.work().await.0, 200);
        let children = Sleepers(farm.pids_in("pids", 2).await);
        assert!(children.0.iter().all(is_alive));

        let _farm = if ending == "stop" {
            farm.stop_run(1).await;
            farm
        } else {
            let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
            farm.restart_notice("setup", "retry").await;
            farm
        };

        wait_for(|| !children.0.iter().any(is_alive)).await;
    }
}

const RETAG: &str = "--add-label ready-for-agent";
const START_WRITES: [&str; 4] = [CLAIM, UNREADY, RELEASE, RETAG];

/// Work item 41 as a seed of `command`, beside the one that has the only farmhand.
fn in_line(command: &str, assignees: &[&str], writes: &[&str]) -> Value {
    let ready: &[&str] = &["ready-for-agent"];
    let labels = if command == "work" { ready } else { &[] };
    let (now, live) = (facts(labels, assignees), json!({"until": "/never"}));
    beside(triage_scenario(now, writes, live), 100..101)
}

impl TriageFarm {
    /// Run 2 waits for the farmhand of run 1.
    async fn waits_to(command: &str) -> TriageFarm {
        let farm = TriageFarm::full().await;
        farm.host.script(&in_line(command, &[], &START_WRITES));
        let fresh = |poll: &Value| item(poll, TRIAGED).is_some_and(|w| w["state"] != "needs-info");
        poll_until(&farm.host, fresh).await;
        let (status, body) = farm.start_run(command, &run_settings()).await;
        assert_eq!(status, 200, "{body}");
        farm.until_run_is("waiting").await;
        farm
    }

    /// `waits_to`, and the start of run 2 hangs right after its claim. Run 1 goes before it again.
    async fn hangs_after_the_claim(command: &str) -> TriageFarm {
        let farm = TriageFarm::waits_to(command).await;
        farm.host.hang_after("gh", "--add-assignee");
        assert_eq!(farm.command("pause", &json!({})).await.0, 200);
        wait_for(|| farm.host.tracker_writes() == [CLAIM]).await;
        assert_eq!(farm.command("retry", &json!({})).await.0, 200);
        farm
    }

    fn kill_the_factory(&mut self) {
        self.host.child.kill().unwrap();
        self.host.child.wait().unwrap();
    }

    fn has_a_trace_of_the_start(&self) -> bool {
        self.worktree().exists() || self.has_branch(BRANCH)
    }

    /// From here on the remote takes each connection of the clone and never answers.
    fn silence_the_remote(&self) {
        let pids = self.data.path().join("fetches");
        let hangs = format!("echo $$ >> '{}'; exec sleep 60 #", pids.display());
        let set = ["config", "remote.origin.uploadpack", &hangs];
        git(self.clone.path(), &set);
    }

    fn pids_of_fetches(&self) -> Vec<Value> {
        let pids = std::fs::read_to_string(self.data.path().join("fetches"));
        let pids = pids.unwrap_or_default();
        pids.lines().map(|pid| pid.parse().unwrap()).collect()
    }
}

#[tokio::test]
async fn a_waiting_plant_whose_fetch_never_answers_ends_in_a_notice() {
    let mut farm = TriageFarm::waits_to("work").await;
    farm.kill_the_factory();
    farm.silence_the_remote();
    let scenario = in_line("work", &[], &START_WRITES);
    farm.host = Host::start_with_env(farm.data.path(), scenario, &[GIT_TIMEOUT]);
    farm.stop_run(1).await;

    farm.until_not_started(GIT_TIMED_OUT).await;

    let fetches = Sleepers(farm.pids_of_fetches());
    assert_eq!(fetches.0.len(), 1);
    wait_for(|| !fetches.0.iter().any(is_alive)).await;
    assert_eq!(busy_farmhands(&farm.host).await, json!([]));
    assert_eq!(farm.host.tracker_writes(), [""; 0]);
    assert!(!farm.has_a_trace_of_the_start());
}

#[tokio::test]
async fn a_waiting_plant_cut_off_after_its_claim_is_taken_back_and_starts_afresh() {
    for (command, stage, writes) in [
        ("triage", "triage", vec![RELEASE, CLAIM]),
        ("work", "verify", vec![RELEASE, RETAG, CLAIM, UNREADY]),
    ] {
        let farm = TriageFarm::hangs_after_the_claim(command).await;

        let farm = farm.restarted(in_line(command, &[], &START_WRITES));

        farm.until_agents_started(1).await;
        farm.stop_run(1).await;
        farm.until_run_is_at("running", stage).await;
        farm.until_agents_started(2).await;
        farm.inbox_of(0).await;
        assert_eq!(farm.host.tracker_writes(), writes);
        wait_for(|| farm.worktrees() == 1).await;
        farm.stop_run(2).await;
        let writes = farm.host.tracker_writes();
        assert_eq!(writes[writes.len() - 1], RELEASE, "the claim is its own");
    }
}

#[tokio::test]
async fn a_plant_with_a_free_farmhand_that_is_cut_off_is_taken_back_and_starts_afresh() {
    for (command, stage, labels, writes) in [
        ("triage", "triage", vec![], vec![RELEASE, CLAIM]),
        (
            "work",
            "verify",
            vec!["ready-for-agent"],
            vec![RELEASE, RETAG, CLAIM, UNREADY],
        ),
    ] {
        let live = json!({"until": "/never"});
        let scenario = triage_scenario(facts(&labels, &[]), &START_WRITES, live);
        let farm = TriageFarm::start(&scenario).await;
        farm.host.hang_after("gh", "--add-assignee");
        let settings = run_settings();
        tokio::select! {
            answer = farm.start_run(command, &settings) => panic!("{answer:?}"),
            () = wait_for(|| farm.host.tracker_writes() == [CLAIM]) => {}
        }
        let poll = poll_until(&farm.host, |_| true).await;
        assert_eq!(item(&poll, TRIAGED).unwrap()["pending"], true);
        assert_eq!(poll["runs"], json!({}), "it waits for no farmhand");

        let farm = farm.restarted(scenario);

        farm.until_run_is_at("running", stage).await;
        farm.until_agents_started(1).await;
        farm.inbox_of(0).await;
        assert_eq!(farm.host.tracker_writes(), writes);
        assert_eq!(farm.worktrees(), 1);
        farm.stop_run(1).await;
        let writes = farm.host.tracker_writes();
        assert_eq!(writes[writes.len() - 1], RELEASE, "the claim is its own");
    }
}

#[tokio::test]
async fn an_un_plant_takes_back_what_a_cut_off_start_left_on_its_own_tracker_or_says_why_not() {
    let farm = TriageFarm::hangs_after_the_claim("work").await;
    let farm = farm.restarted(in_line("work", &["kurokeita"], &[]));
    farm.until_agents_started(1).await;

    let (status, body) = farm.command_of(2, "stop", &json!({})).await;

    assert_eq!(status, 502, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("could not be taken back"), "{error}");
    farm.until_run_is("waiting").await;

    let scenario = in_line("work", &["kurokeita"], &START_WRITES);
    farm.host.script(&with_widgets_too(scenario));
    let (clone, theirs) = (farm.clone.path(), "https://github.com/acme/widgets");
    git(clone, &["remote", "set-url", "origin", theirs]);
    assert_eq!(edit_project(&farm.host, 1, clone, theirs).await.0, 200);
    farm.stop_run(2).await;

    assert!(!farm.has_a_trace_of_the_start());
    let writes = farm.host.tracker_writes();
    assert_eq!(writes, [RELEASE, RETAG].repeat(2));
    let ours = |call: &Value| call["gh"][4] == THIS_REPO;
    assert!(farm.host.calls("gh").iter().all(ours));
}

#[tokio::test]
async fn a_cut_off_start_is_taken_back_in_the_clone_where_it_was_made() {
    let farm = TriageFarm::hangs_after_the_claim("work").await;
    let farm = farm.restarted(in_line("work", &["kurokeita"], &START_WRITES));
    farm.until_agents_started(1).await;
    let other = clone_with_origin(Some(OUR_URL));
    let commit = ["commit", "-q", "--allow-empty", "-m", "only here"];
    git(other.path(), &commit);
    git(other.path(), &["branch", BRANCH]);
    std::fs::remove_dir_all(farm.clone.path().join(".claude/worktrees")).unwrap();
    let (status, body) = edit_project(&farm.host, 1, other.path(), OUR_URL).await;
    assert_eq!(status, 200, "{body}");

    farm.stop_run(2).await;

    git(other.path(), &["rev-parse", "--verify", BRANCH]);
    assert!(!farm.has_branch(BRANCH), "the start made it");
}

#[tokio::test]
async fn a_cut_off_plant_that_cannot_start_leaves_nothing_behind_or_says_what() {
    for (assignee, writes, why) in [
        (
            "someone-else",
            &START_WRITES[..],
            "assigned to someone-else",
        ),
        ("kurokeita", &[], "could not be taken back"),
    ] {
        let farm = TriageFarm::hangs_after_the_claim("work").await;

        let farm = farm.restarted(in_line("work", &[assignee], writes));

        farm.until_agents_started(1).await;
        farm.stop_run(1).await;
        farm.until_not_started(why).await;
        assert_eq!(farm.host.tracker_writes(), [RELEASE, RETAG]);
        assert!(!farm.has_a_trace_of_the_start());
    }
}

/// As a big checkout does: files come in while others go.
const WRITES: &str = "all=$(seq 1000); while :; do for i in $all; do : > busy$i; done; done";

impl TriageFarm {
    /// The factory is gone, and the git that cuts the worktree of run 2 lives on in `checkout`, a
    /// shell command. With the process ids of that git and of what it started.
    async fn cut_off_in_its_checkout(command: &str, checkout: &str) -> (TriageFarm, Vec<Value>) {
        let (mut farm, pids) = TriageFarm::in_its_checkout(command, checkout).await;
        farm.kill_the_factory();
        git(farm.clone.path(), &["config", "filter.slow.smudge", "cat"]);
        (farm, pids)
    }

    /// The same with the factory alive.
    async fn in_its_checkout(command: &str, checkout: &str) -> (TriageFarm, Vec<Value>) {
        let farm = TriageFarm::waits_to(command).await;
        let clone = farm.clone.path();
        std::fs::write(clone.join(".gitattributes"), "* filter=slow\n").unwrap();
        git(clone, &["add", "."]);
        git(clone, &["commit", "-q", "-m", "slow"]);
        git(clone, &["push", "-q", "origin", "HEAD:main"]);
        let mark = farm.fake_file("checkout");
        let slow = format!("echo $PPID $$ > '{mark}'; {checkout}");
        git(clone, &["config", "filter.slow.smudge", &slow]);
        farm.stop_run(1).await;
        let pids = || std::fs::read_to_string(&mark).unwrap_or_default();
        wait_for(|| pids().ends_with('\n')).await;
        let mut pids: Vec<i64> = pids()
            .split_whitespace()
            .map(|p| p.parse().unwrap())
            .collect();
        let parent = Command::new("ps")
            .args(["-o", "ppid=", "-p", &pids[0].to_string()])
            .output()
            .unwrap();
        let parent = String::from_utf8(parent.stdout).unwrap();
        pids.insert(0, parent.trim().parse().unwrap());
        (farm, pids.into_iter().map(Value::from).collect())
    }
}

#[tokio::test]
async fn a_factory_on_a_copied_data_folder_ends_no_git_of_the_original() {
    for (command, stage) in [("work", "verify"), ("triage", "triage")] {
        let hold = tempfile::NamedTempFile::new().unwrap();
        let held = format!(
            "while [ -e '{}' ]; do sleep 0.1; done; cat",
            hold.path().display()
        );
        let (farm, pids) = TriageFarm::in_its_checkout(command, &held).await;
        let gits = Sleepers(pids);
        let copy = copy_of(farm.data.path());

        // Without a tracker no Plant starts, so the run waits for the un-plant.
        for start in ["first", "second"] {
            let other = Host::start_with(copy.path(), json!({}));
            let (status, body) = send(
                reqwest::Method::POST,
                &other,
                "/api/runs/2/stop",
                &json!({}),
            )
            .await;
            assert!(gits.0.iter().all(is_alive), "{command}, {start} start");
            assert_eq!(status, 502, "{body}");
            let error = body["error"].as_str().unwrap();
            assert!(error.contains("another factory"), "{error}");
            let gives_up = error.contains("does not take it back later");
            assert!(!gives_up, "the next un-plant takes it back: {error}");
        }

        let other = Host::start_with(copy.path(), in_line(command, &[], &START_WRITES));
        let not_started = |s: &Value| s["inbox"][0]["reason"] == "not started";
        let notice = snapshot_until(&other, not_started).await["inbox"][0].clone();
        let body = notice["body"].as_str().unwrap();
        assert!(body.contains("another factory"), "{notice}");
        let names_a_write = body.contains("on the tracker");
        assert!(!names_a_write, "it never got to its writes: {notice}");
        assert_eq!(other.tracker_writes(), [""; 0]);
        assert!(gits.0.iter().all(is_alive), "{command}");

        drop(hold);
        farm.until_run_is_at("running", stage).await;
        farm.inbox_of(0).await;
        assert_eq!(farm.worktrees(), 1);
    }
}

#[tokio::test]
async fn a_cut_off_plant_that_is_refused_over_a_git_of_another_factory_names_what_it_left() {
    for (command, stage) in [("work", "verify"), ("triage", "triage")] {
        let farm = TriageFarm::hangs_after_the_claim(command).await;
        let clone = farm.clone.path().to_str().unwrap().to_string();
        let worktree = worktree_in(farm.clone.path(), farm.data.path(), command, OUR_ITEM);
        let path = worktree.display();
        let other = tempfile::tempdir().unwrap();
        let mut theirs = git_worktree_of(other.path(), "remove", &worktree);
        let _ends_with_the_test = Sleepers(vec![theirs.id().into()]);

        let farm = farm.restarted(in_line(command, &["kurokeita"], &START_WRITES));
        farm.until_agents_started(1).await;
        farm.stop_run(1).await;

        let remove = format!("git -C '{clone}' worktree remove --force --force '{path}'");
        let delete = format!("git -C '{clone}' branch -D '{BRANCH}'");
        let left = if command == "work" {
            format!(
                "- The worktree: run `{remove}`. If git refuses, delete the folder and run it again.\n- The branch `{BRANCH}`: run `{delete}` after that.\n- The claim on the tracker: unassign yourself.\n- The tag `ready-for-agent` on the tracker: add it again."
            )
        } else {
            "- The worktree: the next triage of this work item replaces it.\n- The claim on the tracker: unassign yourself.".into()
        };
        farm.until_not_started(&format!(
            "try again once it has ended.\n\nThe cut-off start can have left what is listed here, and the host does not take it back later. If that git is not another factory's, do this once it has ended and before a new run of this work item starts:\n\n{left}"
        ))
        .await;
        assert!(worktree.exists());
        assert_eq!(farm.has_branch(BRANCH), command == "work");
        assert_eq!(farm.host.tracker_writes(), [""; 0], "the claim stays");

        theirs.kill().unwrap();
        theirs.wait().unwrap();
        let (status, body) = farm.start_run(command, &run_settings()).await;
        assert_eq!(status, 409, "{command}: {body}");

        // As the Notice says.
        farm.host.script(&in_line(command, &[], &START_WRITES));
        if command == "work" {
            for by_hand in [remove, delete] {
                let ran = Command::new("sh").args(["-c", &by_hand]).status();
                assert!(ran.unwrap().success(), "{by_hand}");
            }
        }
        let (status, body) = farm.start_run(command, &run_settings()).await;
        assert_eq!(status, 200, "{command}: {body}");
        farm.until_run_is_at("running", stage).await;
        assert_eq!(farm.worktrees(), 1);
    }
}

#[tokio::test]
async fn a_plant_whose_checkout_outlives_the_factory_is_taken_back_and_starts_afresh() {
    for (command, stage) in [("work", "verify"), ("triage", "triage")] {
        let (farm, pids) = TriageFarm::cut_off_in_its_checkout(command, WRITES).await;
        let gits = Sleepers(pids);
        assert!(gits.0.iter().all(is_alive));

        let farm = farm.restarted(in_line(command, &[], &START_WRITES));

        farm.until_run_is_at("running", stage).await;
        farm.inbox_of(0).await;
        // On its way out, that git would delete the folder of the new start.
        assert!(!gits.0.iter().any(is_alive));
        assert_eq!(farm.worktrees(), 1);
    }
}

#[tokio::test]
async fn a_checkout_that_cannot_be_ended_leaves_no_branch_that_blocks_the_next_plant() {
    let (farm, pids) = TriageFarm::cut_off_in_its_checkout("work", WRITES).await;
    let gits = Sleepers(pids);
    // No Plant starts before a good poll, so `ps` is broken in time.
    let farm = farm.restarted(json!({}));
    farm.host.replace("ps", "#!/bin/sh\nexit 1\n");
    // Under load git can win against the writer, so its removal meets a file that it cannot delete.
    let stuck = farm.worktree().join("stuck");
    let script = format!(
        "#!/bin/sh\ncase \"$*\" in *'worktree remove'*) mkdir '{0}' && : > '{0}/file' && chmod 555 '{0}';; esac\nPATH=${{PATH#*:}}\nexec git \"$@\"\n",
        stuck.display()
    );
    farm.host.replace("git", &script);
    farm.host.script(&in_line("work", &[], &START_WRITES));

    farm.until_not_started("not a git worktree").await;

    assert!(gits.0.iter().all(is_alive));
    assert_eq!(farm.worktrees(), 0);
    assert!(!farm.has_branch(BRANCH));

    std::fs::remove_file(farm.host.fakes.path().join("git")).unwrap();
    let writable = std::os::unix::fs::PermissionsExt::from_mode(0o755);
    std::fs::set_permissions(&stuck, writable).unwrap();
    // Without its filter that git fails, and deletes the folder.
    drop(Sleepers(gits.0[2..].to_vec()));
    wait_for(|| !gits.0.iter().any(is_alive)).await;
    assert!(!farm.worktree().exists());
    let (status, body) = farm.work().await;
    assert_eq!(status, 200, "{body}");
    farm.until_run_is_at("running", "verify").await;
}

#[tokio::test]
async fn a_waiting_plant_cut_off_in_its_checkout_starts_after_the_restart() {
    // A power cut leaves a locked worktree. On a signal git removes the folder and keeps the branch.
    for signal in ["-KILL", "-TERM"] {
        let (farm, pids) = TriageFarm::cut_off_in_its_checkout("work", "exec sleep 60").await;
        for pid in &pids {
            let _ = Command::new("kill")
                .args([signal, &pid.to_string()])
                .status();
        }
        wait_for(|| !pids.iter().any(is_alive)).await;
        let clone = farm.clone.path();
        let list = git(clone, &["worktree", "list", "--porcelain"]);
        assert_eq!(list.contains("locked"), signal == "-KILL", "{list}");
        assert!(farm.has_branch(BRANCH));

        let farm = farm.restarted(in_line("work", &[], &START_WRITES));

        farm.until_run_is_at("running", "verify").await;
        farm.inbox_of(0).await;
        assert_eq!(farm.host.tracker_writes(), [CLAIM, UNREADY]);
    }
}

/// Leaves a file in the folder of the cut-off start, and drops git's record of that worktree.
fn forget_the_worktree(farm: &TriageFarm, command: &str) -> std::path::PathBuf {
    let worktree = worktree_in(farm.clone.path(), farm.data.path(), command, OUR_ITEM);
    let left = worktree.join("left");
    std::fs::write(&left, "").unwrap();
    std::fs::remove_dir_all(farm.clone.path().join(".git/worktrees")).unwrap();
    assert_eq!(farm.worktrees(), 0);
    left
}

/// As a git that is killed while it deletes: it drops the record first.
async fn forgotten_by_git(command: &str) -> (TriageFarm, std::path::PathBuf) {
    let farm = killed_in_its_checkout(command).await;
    let left = forget_the_worktree(&farm, command);
    (farm, left)
}

/// The factory and its git are gone, and git still knows the worktree.
async fn killed_in_its_checkout(command: &str) -> TriageFarm {
    let (farm, pids) = TriageFarm::cut_off_in_its_checkout(command, "exec sleep 60").await;
    let gits = Sleepers(pids);
    for pid in &gits.0 {
        let kill = ["-KILL", &pid.to_string()];
        let _ = Command::new("kill").args(kill).status();
    }
    wait_for(|| !gits.0.iter().any(is_alive)).await;
    farm
}

/// The factory and its git are gone before that git made the worktree of run 2.
async fn killed_in_its_fetch(command: &str) -> TriageFarm {
    let mut farm = TriageFarm::waits_to(command).await;
    farm.silence_the_remote();
    farm.stop_run(1).await;
    wait_for(|| !farm.pids_of_fetches().is_empty()).await;
    farm.kill_the_factory();
    drop(Sleepers(farm.pids_of_fetches()));
    let unset = ["config", "--unset", "remote.origin.uploadpack"];
    git(farm.clone.path(), &unset);
    farm
}

impl TriageFarm {
    /// Makes the folder at the path of the worktree by hand, with a file. Returns both.
    fn make_by_hand(&self, command: &str) -> [std::path::PathBuf; 2] {
        let folder = worktree_in(self.clone.path(), self.data.path(), command, OUR_ITEM);
        std::fs::create_dir_all(&folder).unwrap();
        let notes = folder.join("notes.md");
        std::fs::write(&notes, "mine").unwrap();
        [folder, notes]
    }
}

#[tokio::test]
async fn a_restart_never_deletes_a_folder_that_was_made_by_hand_since_the_cut_off_start() {
    for (command, stage) in [("work", "verify"), ("triage", "triage")] {
        for git_made_one in [false, true] {
            let farm = if git_made_one {
                let farm = killed_in_its_checkout(command).await;
                let [checkout, _] = farm.make_by_hand(command);
                std::fs::remove_dir_all(checkout).unwrap();
                farm
            } else {
                killed_in_its_fetch(command).await
            };
            let [folder, notes] = farm.make_by_hand(command);

            let farm = farm.restarted(in_line(command, &[], &START_WRITES));

            farm.until_not_started("Move or remove it").await;
            let case = format!("{command}, git made one: {git_made_one}");
            let kept = std::fs::read_to_string(&notes).unwrap_or_default();
            assert_eq!(kept, "mine", "{case}");

            std::fs::rename(&folder, farm.data.path().join("moved")).unwrap();
            if git_made_one && command == "work" {
                let (_, body) = farm.work().await;
                let error = body["error"].as_str().unwrap();
                assert!(error.contains("already exists"), "{case}: {error}");
                git(farm.clone.path(), &["branch", "-D", BRANCH]);
            }
            let (status, body) = farm.start_run(command, &run_settings()).await;
            assert_eq!(status, 200, "{case}: {body}");
            farm.until_run_is_at("running", stage).await;
        }
    }
}

#[tokio::test]
async fn an_un_plant_never_deletes_a_folder_that_was_made_by_hand_since_the_cut_off_start() {
    let farm = killed_in_its_checkout("work").await;
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    let [_, notes] = farm.make_by_hand("work");
    // Without a tracker no Plant starts, so the run waits for the un-plant.
    let farm = farm.restarted(json!({}));

    farm.stop_run(2).await;

    assert_eq!(std::fs::read_to_string(notes).unwrap(), "mine");
}

#[tokio::test]
async fn a_folder_that_was_made_by_hand_stays_after_the_tracker_refused_an_un_plant() {
    let farm = TriageFarm::hangs_after_the_claim("triage").await;
    let [checkout, _] = farm.make_by_hand("triage");
    std::fs::remove_dir_all(checkout).unwrap();
    let [_, notes] = farm.make_by_hand("triage");
    let farm = farm.restarted(in_line("triage", &["kurokeita"], &[]));
    farm.until_agents_started(1).await;

    let (status, body) = farm.command_of(2, "stop", &json!({})).await;

    assert_eq!(status, 502, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("could not be taken back"), "{error}");
    assert!(error.contains("Move or remove it"), "{error}");

    farm.host.script(&in_line("triage", &[], &START_WRITES));
    farm.stop_run(1).await;
    farm.until_not_started("Move or remove it").await;
    assert_eq!(std::fs::read_to_string(notes).unwrap(), "mine");
}

#[tokio::test]
async fn a_folder_that_was_made_by_hand_during_the_fetch_of_a_start_stays() {
    for (command, labels) in [("work", &["ready-for-agent"][..]), ("triage", &[])] {
        let scenario = triage_scenario(facts(labels, &[]), &START_WRITES, json!({}));
        let farm = TriageFarm::start(&scenario).await;
        let [folder, notes] = farm.make_by_hand(command);
        std::fs::remove_dir_all(&folder).unwrap();
        let (folder, file) = (folder.display(), notes.display());
        let makes = format!("mkdir '{folder}' && printf mine > '{file}'; git-upload-pack");
        let set = ["config", "remote.origin.uploadpack", &makes];
        git(farm.clone.path(), &set);

        let (status, body) = farm.start_run(command, &run_settings()).await;

        assert_eq!(status, 502, "{body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains("Move or remove it"), "{error}");
        assert_eq!(std::fs::read_to_string(notes).unwrap(), "mine");
        assert!(!farm.has_branch(BRANCH));
    }
}

#[tokio::test]
async fn a_file_that_was_added_to_a_cut_off_checkout_goes_with_it() {
    let farm = killed_in_its_checkout("work").await;
    let [_, notes] = farm.make_by_hand("work");

    let farm = farm.restarted(in_line("work", &[], &START_WRITES));

    farm.until_run_is_at("running", "verify").await;
    farm.inbox_of(0).await;
    assert!(!notes.exists());
}

#[tokio::test]
async fn a_cut_off_checkout_stays_when_ps_shows_its_git_with_another_path() {
    for (command, why) in [
        ("work", "not a git worktree"),
        ("triage", "could not remove the old worktree"),
    ] {
        let (farm, pids) = TriageFarm::cut_off_in_its_checkout(command, "exec sleep 60").await;
        let gits = Sleepers(pids);
        let left = forget_the_worktree(&farm, command);
        // No Plant starts before a good poll, so `ps` is replaced in time.
        let farm = farm.restarted(json!({}));
        let escapes = r"s#/\.claude/#/\\040.claude/#";
        let script = format!("#!/bin/sh\nPATH=${{PATH#*:}}\nps \"$@\" | sed '{escapes}'\n");
        farm.host.replace("ps", &script);
        farm.host.script(&in_line(command, &[], &START_WRITES));

        farm.until_not_started(why).await;

        assert!(left.exists());
        assert!(gits.0.iter().all(is_alive));
    }
}

#[tokio::test]
async fn a_cut_off_checkout_stays_when_the_host_cannot_see_whether_its_git_is_alive() {
    let (farm, left) = forgotten_by_git("work").await;
    // No Plant starts before a good poll, so `ps` is broken in time.
    let farm = farm.restarted(json!({}));
    farm.host.replace("ps", "#!/bin/sh\nexit 1\n");
    farm.host.script(&in_line("work", &[], &START_WRITES));

    farm.until_not_started("not a git worktree").await;

    assert!(left.exists());
    assert!(!farm.has_branch(BRANCH));
}

#[tokio::test]
async fn a_triage_start_deletes_an_old_folder_only_when_the_host_can_see_that_no_git_is_alive() {
    let (farm, left) = forgotten_by_git("triage").await;
    // No Plant starts before a good poll, so `ps` is broken in time.
    let farm = farm.restarted(json!({}));
    farm.host.replace("ps", "#!/bin/sh\nexit 1\n");
    farm.host.script(&in_line("triage", &[], &START_WRITES));

    farm.until_not_started("could not remove the old worktree")
        .await;

    assert!(left.exists());

    std::fs::remove_file(farm.host.fakes.path().join("ps")).unwrap();
    let (status, body) = farm.start_run("triage", &run_settings()).await;
    assert_eq!(status, 200, "{body}");
    farm.until_run_is_at("running", "triage").await;
    assert!(!left.exists());
    assert_eq!(farm.worktrees(), 1);
}

#[tokio::test]
async fn a_cut_off_checkout_that_git_has_forgotten_is_deleted_and_starts_afresh() {
    let (farm, left) = forgotten_by_git("work").await;

    let farm = farm.restarted(in_line("work", &[], &START_WRITES));

    farm.until_run_is_at("running", "verify").await;
    farm.inbox_of(0).await;
    assert!(!left.exists());
    assert_eq!(farm.worktrees(), 1);
}

#[tokio::test]
async fn a_restart_never_deletes_a_worktree_that_the_cut_off_start_did_not_make() {
    let farm = TriageFarm::stopped().await;
    let head = farm.head();
    let notes = farm.worktree().join("notes.md");
    std::fs::write(&notes, "mine").unwrap();
    let live = json!({"until": "/never"});
    let scenario = triage_scenario(facts(&["ready-for-agent"], &[]), &START_WRITES, live);
    farm.host.script(&scenario);
    let is_free = |poll: &Value| item(poll, TRIAGED).is_some_and(|w| w["state"] != "in-progress");
    poll_until(&farm.host, is_free).await;
    let writes = farm.host.tracker_writes().len();
    farm.host.hang_after("gh", "--add-assignee");
    let settings = run_settings();
    tokio::select! {
        answer = farm.start_run("work", &settings) => panic!("{answer:?}"),
        () = wait_for(|| farm.host.tracker_writes().len() > writes) => {}
    }

    let farm = farm.restarted(scenario);

    farm.until_run_is_at("running", "verify").await;
    farm.inbox_of(0).await;
    assert_eq!(farm.host.tracker_writes()[0], RELEASE, "it was taken back");
    assert_eq!(std::fs::read_to_string(notes).unwrap(), "mine");
    assert_eq!(farm.head(), head);
}

#[tokio::test]
async fn a_restart_never_deletes_a_branch_that_the_cut_off_start_did_not_make() {
    let mut farm = TriageFarm::waits_to("work").await;
    let clone = farm.clone.path();
    git(clone, &["branch", BRANCH]);
    let mark = farm.fake_file("fetch");
    let hangs = format!("echo $$ > '{mark}'; exec sleep 60 #");
    git(clone, &["config", "remote.origin.uploadpack", &hangs]);
    farm.stop_run(1).await;
    let pid = || std::fs::read_to_string(&mark).unwrap_or_default();
    wait_for(|| pid().ends_with('\n')).await;
    farm.kill_the_factory();
    drop(Sleepers(vec![pid().trim().parse::<i64>().unwrap().into()]));
    let clone = farm.clone.path();
    git(clone, &["config", "--unset", "remote.origin.uploadpack"]);

    let farm = farm.restarted(in_line("work", &[], &START_WRITES));

    farm.until_not_started(BRANCH).await;
    assert!(farm.has_branch(BRANCH));
}

#[tokio::test]
async fn a_cut_off_start_on_azure_devops_gives_back_the_owner_the_state_and_the_tag() {
    let seed = azure_seed("New", "ready-for-agent", "");
    let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
    let untagged = with_rev(azure_seed("Committed", "", "me"), 5);
    let taken = with_rev(azure_seed("New", "ready-for-agent", "octocat"), 6);
    let scenario = |now: &Value, writes: &[Value]| azure_run_scenario(now, writes, &json!({}));
    let mut runs = AzureRuns::start(scenario(&seed, &[])).await;
    runs.farm.host.hang_after("az", "--resource batch");
    let writes = [
        az_update(&CLAIM_AND_COMMIT, &claimed),
        az_patch(4, &[set_tags("")], 200, &json!({})),
    ];
    runs.farm.host.script(&scenario(&seed, &writes));
    let settings = run_settings();
    tokio::select! {
        answer = runs.command("work", &settings) => panic!("{answer:?}"),
        () = wait_for(|| runs.writes().len() == 2) => {}
    }

    runs.restart_without_a_tracker();
    runs.put("taken.json", &scenario(&taken, &[]));
    let undo = [
        set_field("AssignedTo", ""),
        set_field("State", "New"),
        set_tags("ready-for-agent"),
    ];
    let undone = then(az_patch(5, &undo, 200, &json!({})), "taken.json");
    runs.farm.host.script(&scenario(&untagged, &[undone]));

    // Until the first good poll the inbox can hold the Notice of a failed one.
    let not_started = |s: &Value| {
        let inbox = s["inbox"].as_array().unwrap();
        inbox.len() == 1 && inbox[0]["reason"] == "not started"
    };
    let notice = snapshot_until(&runs.farm.host, not_started).await["inbox"][0].clone();
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("assigned to octocat"), "{notice}");
    assert_eq!(runs.writes(), [json!(undo)]);
    assert_eq!((runs.worktrees(), runs.branches()), (0, String::new()));
}

impl AzureRuns {
    fn restart_without_a_tracker(&mut self) {
        self.farm.host.child.kill().unwrap();
        self.farm.host.child.wait().unwrap();
        self.farm.host = Host::start_with(self.farm.data.path(), json!({}));
    }
}

#[tokio::test]
async fn a_start_with_no_tracker_keeps_the_line_until_a_good_poll() {
    let farm = TriageFarm::full().await;
    assert_eq!(farm.plant_item(101).await.0, 200);
    assert_eq!(farm.plant().await.0, 200);
    assert_eq!(farm.plant_item(102).await.0, 200);

    let farm = farm.restarted(json!({}));

    poll_until(&farm.host, |p| p["status"] == "failed").await;
    farm.stop_run(4).await;
    let states = "SELECT group_concat(state) FROM runs WHERE id > 1";
    let states: String = farm.db().query_row(states, [], |r| r.get(0)).unwrap();
    assert_eq!(states, "waiting,waiting,stopped");
    let notices = farm.inbox_of(2).await;
    assert_eq!(notices[0]["workItem"], 100, "the run at work");
    assert_eq!(notices[1]["reason"], "poll failed");

    let seed = facts(&["needs-info"], &[]);
    let back = triage_scenario(seed, &[CLAIM, RELEASE], json!({"until": "/never"}));
    farm.host.script(&beside(back, 100..103));
    until_at_work(&farm.host, &[101]).await;
    farm.until_agents_started(1).await;
    farm.stop_run(2).await;
    until_at_work(&farm.host, &[TRIAGED]).await;
    farm.inbox_of(1).await;
}

#[tokio::test]
async fn a_project_with_no_tracker_after_a_restart_does_not_hold_up_the_line_of_another() {
    let mut two = TwoProjects::start().await;
    two.plant(1, TRIAGED).await;
    two.farm.until_agents_started(1).await;
    two.plant(1, 100).await;
    two.plant(2, 100).await;
    let mut theirs = TwoProjects::scenario();
    let of_ours = |call: &Value| {
        let args = call["args"].to_string();
        args.contains("owner=kurokeita") || args.contains(THIS_REPO)
    };
    theirs["gh"]
        .as_array_mut()
        .unwrap()
        .retain(|call| !of_ours(call));

    two.farm = two.farm.restarted(theirs);

    two.until_the_farmhand_is_at(2, 100).await;
    two.farm.until_agents_started(1).await;
    two.farm.host.script(&TwoProjects::scenario());
    two.farm.stop_run(3).await;
    two.until_the_farmhand_is_at(1, 100).await;
}

#[tokio::test]
async fn a_slow_first_poll_after_a_restart_does_not_cost_the_oldest_plant_its_place() {
    let mut two = TwoProjects::start().await;
    two.plant(1, TRIAGED).await;
    two.farm.until_agents_started(1).await;
    two.plant(2, 100).await;
    two.plant(1, 100).await;
    let answers = two.farm.data.path().join("answers");
    let mut slow = TwoProjects::scenario();
    for call in slow["gh"].as_array_mut().unwrap() {
        if call["args"].to_string().contains("owner=acme") {
            call["until"] = json!(answers);
        }
    }

    two.farm = two.farm.restarted(slow);

    poll_until(&two.farm.host, |first| first["status"] == "ok").await;
    std::fs::write(answers, "").unwrap();
    two.until_the_farmhand_is_at(2, 100).await;
}

#[tokio::test]
async fn a_restart_drops_a_clicked_teardown_that_waited_and_says_so() {
    let farm = TriageFarm::full_with_a_worktree().await;
    assert_eq!(farm.tear_down().await.0, 200);
    farm.until_teardown_is(true).await;
    let teardown = |farm: &TriageFarm| {
        let stages = working(farm.teardown_held_by("go"));
        let holder = facts(&[], &["kurokeita"]);
        beside(triage_scenario(holder, &[], stages), 100..101)
    };
    let scenario = teardown(&farm);

    let farm = farm.restarted(scenario);

    let notices = farm.inbox_of(2).await;
    let due = notices
        .iter()
        .find(|n| n["reason"] == "teardown due")
        .unwrap();
    assert_eq!(due["actions"], json!(["teardown"]));
    let body = due["body"].as_str().unwrap();
    assert!(
        body.contains("restarted") && body.contains("folder is still there"),
        "{body}"
    );
    let idle = json!({"tearingDown": false, "waiting": false});
    poll_until(&farm.host, |p| p["worktrees"]["41"] == idle).await;
    assert!(farm.worktree().exists());
    assert!(farm.host.calls("claude").is_empty());

    farm.host.script(&teardown(&farm));
    std::fs::write(farm.fake_file("go"), "").unwrap();
    assert_eq!(farm.tear_down().await.0, 200);
    wait_for(|| !farm.worktree().exists()).await;
    farm.inbox_of(1).await;
    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
    farm.inbox_of(1).await;
}

#[tokio::test]
async fn a_clean_teardown_that_waited_at_a_restart_still_runs_unasked() {
    let farm = TriageFarm::full_with_a_worktree().await;
    let head = farm.head_commit();
    farm.squash_merge(json!({}));
    farm.until_teardown_is(true).await;
    let clone = farm.clone.path().display();
    let remove = format!("git -C '{clone}' worktree remove \"$PWD\"");
    let stages = working(json!({"teardown": {"run": remove}}));

    let farm = farm.restarted(triage_scenario(merged(&head), &[], stages));

    wait_for(|| !farm.worktree().exists()).await;
    farm.until_run_is_at("finished", "summary").await;
    let notices = farm.inbox_of(1).await;
    assert_eq!(
        notices[0]["workItem"], 100,
        "only of the run that was at work"
    );
}

fn review_thread(id: &str, is_resolved: bool) -> Value {
    let link = format!("{PULL_REQUEST}#discussion_{id}");
    json!({
        "id": id, "isResolved": is_resolved, "path": "src/poll.rs", "line": 12,
        "comments": {"totalCount": 2, "nodes": [
            {"url": link, "body": format!("{id} is wrong."), "author": {"login": "someone"}},
            {"url": format!("{link}-reply"), "body": "Still.", "author": null},
        ]},
    })
}

/// How the Fix dialog gets `review_thread`.
fn listed_thread(id: &str, addressed: bool) -> Value {
    json!({
        "id": id, "url": format!("{PULL_REQUEST}#discussion_{id}"),
        "file": "src/poll.rs", "line": 12, "addressed": addressed,
        "comments": [
            {"author": "someone", "body": format!("{id} is wrong.")},
            {"author": "ghost", "body": "Still."},
        ],
    })
}

impl TriageFarm {
    /// The tracker with open pull requests on work item 41, and `threads` for the call that reads them.
    fn show_threads(&self, facts: Value, threads: Value) {
        let mut scenario = triage_scenario(facts, &[], working(json!({})));
        scenario["gh"].as_array_mut().unwrap().insert(0, threads);
        self.host.script(&scenario);
    }

    async fn until_unresolved(&self, count: Value) -> Value {
        let found = |p: &Value| {
            let item = item(p, TRIAGED).unwrap();
            item["unresolvedThreads"] == count && item["state"] == "drafted"
        };
        poll_until(&self.host, found).await
    }

    async fn to_rework(&self) -> Value {
        let path = format!("/api/projects/1/work-items/{TRIAGED}/rework");
        self.get(&path).await
    }

    /// Stores a rework run that is over and was started with `rows`. Its first stage ended with
    /// `results` and the last commit of the branch.
    fn add_rework_run(&self, id: i64, rows: Value, results: Value) {
        let run = "INSERT INTO runs (id, project_id, work_item, stage, state, claimed, tracker_url, rework, branch)
            SELECT ?1, 1, ?2, 'summary', 'finished', 0, tracker_url, ?3, ?4 FROM projects";
        let rework = json!({"rows": rows, "head": self.head_commit()}).to_string();
        self.db()
            .execute(run, rusqlite::params![id, TRIAGED as i64, rework, BRANCH])
            .unwrap();
        let outcome = json!({"status": "done", "summary": "Fixed.", "rows": results});
        self.add_agent(id, "rework", &outcome);
    }

    fn add_agent(&self, run: i64, stage: &str, outcome: &Value) {
        let db = self.db();
        let agent = "INSERT INTO agents (run_id, stage, session_id) VALUES (?1, ?2, 's')";
        // The outcome goes first, since a stored agent without one still works.
        let next = "SELECT seq + 1 FROM sqlite_sequence WHERE name = 'agents'";
        let id: i64 = db.query_row(next, [], |r| r.get(0)).unwrap();
        let folder = self.data.path().join(format!("runs/{run}"));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("agent-{id}.outcome.json"));
        std::fs::write(file, outcome.to_string()).unwrap();
        db.execute(agent, rusqlite::params![run, stage]).unwrap();
    }
}

#[tokio::test]
async fn unresolved_review_threads_of_the_runs_own_pull_request_outlive_a_failed_read() {
    let farm = TriageFarm::held(json!({})).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("finished").await;
    let pages: [&[Value]; 2] = [
        &[review_thread("a", false), review_thread("b", true)],
        &[review_thread("c", false)],
    ];

    let drafted = drafted(&["kurokeita"]);
    farm.show_threads(drafted.clone(), review_threads(PULL_REQUEST, &pages));

    let poll = farm.until_unresolved(2.into()).await;
    assert_eq!(poll["status"], "ok");
    let listed = json!([listed_thread("a", false), listed_thread("c", false)]);
    assert_eq!(farm.to_rework().await["threads"], listed);

    let mut failing = review_threads(PULL_REQUEST, &[]);
    failing["stderr"] = "gh: HTTP 502".into();
    failing["exit"] = 1.into();
    farm.show_threads(drafted, failing);

    let poll = poll_until(&farm.host, |p| p["status"] == "failed").await;
    assert_eq!(item(&poll, TRIAGED).unwrap()["unresolvedThreads"], 2);
    assert_eq!(farm.to_rework().await["threads"], listed);
}

#[tokio::test]
async fn only_an_open_pull_request_that_a_run_opened_has_its_threads_read() {
    let farm = TriageFarm::held(json!({})).await;
    let one = review_threads(PULL_REQUEST, &[&[review_thread("a", false)]]);
    let unread = json!({"args": ["never"]});

    // No run has opened it.
    farm.show_threads(drafted(&["kurokeita"]), one.clone());
    farm.until_unresolved(Value::Null).await;

    farm.show_threads(facts(&[], &["kurokeita"]), unread.clone());
    farm.until("working", false).await;
    farm.host.script(&TriageFarm::held_scenario(json!({})));
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is("finished").await;
    farm.show_threads(drafted(&["kurokeita"]), one);
    farm.until_unresolved(1.into()).await;

    // One by hand is open, and the run's own is closed.
    let mut by_hand = drafted(&["kurokeita"]);
    let nodes = &mut by_hand["closedByPullRequestsReferences"]["nodes"];
    let mut closed = nodes[0].clone();
    closed["state"] = "CLOSED".into();
    nodes[0]["url"] = "https://github.com/kurokeita/agents_farm/pull/8".into();
    nodes.as_array_mut().unwrap().push(closed);
    farm.show_threads(by_hand, unread);
    let poll = farm.until_unresolved(Value::Null).await;
    assert_eq!(poll["status"], "ok");

    // The same number in another repository.
    let mut elsewhere = drafted(&["kurokeita"]);
    let nodes = &mut elsewhere["closedByPullRequestsReferences"]["nodes"];
    nodes[0]["url"] = IN_ANOTHER_REPO.into();
    farm.show_threads(
        drafted(&["kurokeita"]),
        review_threads(PULL_REQUEST, &[&[]]),
    );
    farm.until_unresolved(0.into()).await;
    farm.show_threads(elsewhere, review_threads(PULL_REQUEST, &[&[]]));
    farm.until_unresolved(Value::Null).await;
}

#[tokio::test]
async fn parked_findings_stay_listed_without_their_transcripts_until_a_rework_run_fixes_them() {
    let judged = [
        scored("Fixed", 95, "confirmed"),
        scored("Failed", 90, "confirmed"),
        scored("Parked", 60, "confirmed"),
    ];
    let fixes = json!([
        {"finding": 1, "fixed": true, "reason": "In a commit."},
        {"finding": 2, "fixed": false, "reason": "It needs a new table."},
    ]);
    let farm = TriageFarm::held(json!({
        "review": found(json!([finding("Fixed"), finding("Failed"), finding("Parked")])),
        "judge": found(json!(judged)),
        "fix": {"outcome": {"status": "done", "summary": "Fixed one.", "fixes": fixes}},
    }))
    .await;
    farm.work_with_reviewers(1).await;
    farm.until_run_is("finished").await;

    let row = |at: usize, reason: &str| {
        let mut row = judged[at].clone();
        row["run"] = 1.into();
        row["number"] = (at + 1).into();
        row["reason"] = reason.into();
        row
    };
    let failed = row(1, "It needs a new table.");
    let parked = row(2, "Why Parked has 60.");
    let both = json!({"findings": [failed, parked], "threads": []});
    assert_eq!(farm.to_rework().await, both);
    assert_eq!(farm.delete_transcripts().await.0, 200);
    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
    farm.until("working", false).await;
    assert_eq!(farm.to_rework().await, both);

    let picked = |number: u8| json!({"finding": {"run": 1, "number": number}});
    farm.add_rework_run(
        50,
        json!([picked(2), picked(3)]),
        json!([{"row": 1, "result": "failed"}, {"row": 2, "result": "fixed"}, "broken"]),
    );
    assert_eq!(farm.to_rework().await["findings"], json!([failed]));

    let url = format!("{}/api/projects/1/work-items/9999/rework", farm.host.base);
    assert_eq!(reqwest::get(url).await.unwrap().status(), 404);
}

#[tokio::test]
async fn a_thread_that_a_rework_run_fixed_is_addressed_once_it_is_pushed() {
    // Its push ended before the fix.
    let farm = TriageFarm::to_fix(json!({
        "rework": {"run": COMMIT}, "push": {"run": push()},
    }))
    .await;
    farm.fixes(&run_settings(), json!([]), "Fix it.").await;
    farm.until_run_is("finished").await;

    let results = json!([{"row": 1, "result": "fixed"}, {"row": 2, "result": "skipped"}]);
    let pushes = |outcome: Value| {
        farm.script_rework(json!({
            "rework": {"run": COMMIT, "outcome": reworked(&results)},
            "push": {"outcome": outcome},
        }));
    };
    pushes(json!({"status": "blocked", "summary": "Pushed."}));
    let rows = json!([{"thread": {"id": "a"}}, {"thread": {"id": "b"}}]);
    let run = farm.fixes(&run_settings(), rows, "").await;
    farm.until_run_is_at("paused", "push").await;
    let open = json!([listed_thread("a", false), listed_thread("b", false)]);
    assert_eq!(farm.to_rework().await["threads"], open);

    // The agent says that it pushed, and git shows that it did not.
    pushes(json!({"status": "done", "summary": "Pushed."}));
    assert_eq!(farm.command_of(run, "retry", &json!({})).await.0, 200);
    let lacks = |entry: &Value| {
        let body = entry["body"].as_str().unwrap();
        entry["reason"] == "failed" && body.contains(&format!("{BRANCH} lacks"))
    };
    snapshot_until(&farm.host, |s| {
        s["inbox"].as_array().unwrap().iter().any(lacks)
    })
    .await;
    farm.until_run_is_at("paused", "push").await;
    assert_eq!(farm.to_rework().await["threads"], open);

    let silent = json!({"push": {"until": "/never"}});
    farm.script_rework(silent);
    assert_eq!(farm.command_of(run, "retry", &json!({})).await.0, 200);
    wait_for(|| farm.prompts_of("push").len() == 4).await;
    let told = farm.prompts_of("push").pop().unwrap();
    assert!(told.contains(&format!("{BRANCH} lacks")), "{told}");
    farm.stop_run(run).await;
    assert_eq!(farm.to_rework().await["threads"], open);

    // The push of the next run takes the commit of the run before along.
    farm.script_rework(json!({"push": {"run": push()}}));
    farm.fixes(&run_settings(), json!([]), "Look.").await;
    farm.until_run_is("finished").await;

    let addressed = json!([listed_thread("a", true), listed_thread("b", false)]);
    assert_eq!(farm.to_rework().await["threads"], addressed);
}

fn reworked(results: &Value) -> Value {
    json!({"status": "done", "summary": "Fixed.", "rows": results})
}

/// Run 1 parked "Leaks", and its pull request has the threads a and b. `stages` is for the runs
/// after it.
async fn with_a_parked_finding(stages: Value) -> TriageFarm {
    let judged = scored("Leaks", 60, "confirmed");
    let farm = TriageFarm::held(json!({
        "review": found(json!([finding("Leaks")])), "judge": found(json!([judged])),
        "draft-pr": {"run": push()},
    }))
    .await;
    farm.work_with_reviewers(1).await;
    farm.until_run_is("finished").await;
    farm.script_rework(stages);
    farm.until_unresolved(2.into()).await;
    farm
}

const FINDING_AND_THREAD: &str =
    r#"[{"finding": {"run": 1, "number": 1}}, {"thread": {"id": "a"}}]"#;

#[tokio::test]
async fn with_tracker_writes_off_a_rework_run_ends_without_a_push_and_addresses_no_thread() {
    let results = json!([{"row": 1, "result": "fixed"}, {"row": 2, "result": "fixed"}]);
    let farm = with_a_parked_finding(json!({
        "rework": {"run": COMMIT, "outcome": reworked(&results)},
    }))
    .await;
    std::fs::write(farm.fake_file(".env"), "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
    let rows = serde_json::from_str(FINDING_AND_THREAD).unwrap();

    farm.fixes(&run_settings(), rows, "").await;

    farm.until_run_is("finished").await;
    assert_eq!(farm.reached().await, ["rework", "push", "summary"]);
    let left = farm.to_rework().await;
    assert_eq!(left["findings"], json!([]), "the branch holds its fix");
    let open = json!([listed_thread("a", false), listed_thread("b", false)]);
    assert_eq!(left["threads"], open);

    // As a project's own teardown can do it.
    let clone = farm.clone.path();
    let worktree = farm.worktree();
    let remove = ["worktree", "remove", "--force", worktree.to_str().unwrap()];
    git(clone, &remove);
    git(clone, &["branch", "-D", BRANCH]);
    assert_eq!(farm.to_rework().await["findings"][0]["title"], "Leaks");
}

#[tokio::test]
async fn a_row_that_is_reported_as_fixed_without_a_commit_stays_listed() {
    let fixed = reworked(&json!([{"row": 1, "result": "fixed"}, {"row": 2, "result": "fixed"}]));
    let farm = with_a_parked_finding(json!({"rework": {"outcome": fixed}})).await;
    let rows = || serde_json::from_str(FINDING_AND_THREAD).unwrap();
    let is_listed = async || {
        let left = farm.to_rework().await;
        assert_eq!(left["findings"][0]["title"], "Leaks", "{left}");
        assert_eq!(left["threads"][0], listed_thread("a", false));
    };

    farm.fixes(&run_settings(), rows(), "").await;
    farm.until_run_is("finished").await;
    is_listed().await;

    // Forgotten, so the run must not end over it.
    let forgets = json!({"rework": {"run": "echo x > notes.md", "outcome": fixed}});
    farm.script_rework(forgets);
    let run = farm.fixes(&run_settings(), rows(), "").await;
    farm.until_run_is_at("paused", "rework").await;
    let entries = farm.inbox_of(3).await;
    let failed = entries.iter().find(|e| e["reason"] == "failed").unwrap();
    let body = failed["body"].as_str().unwrap();
    assert!(body.contains("?? notes.md"), "{body}");
    is_listed().await;

    // The latest agent's word on a row counts.
    let gives_up = json!([{"row": 1, "result": "failed"}, {"row": 2, "result": "skipped"}]);
    farm.script_rework(json!({"rework": {"outcome": reworked(&gives_up)}}));
    assert_eq!(farm.command_of(run, "retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    let told = farm.prompts_of("rework").pop().unwrap();
    assert!(told.contains("?? notes.md"), "{told}");
    assert_eq!(farm.reached().await, ["rework", "summary"]);
    is_listed().await;
}

#[tokio::test]
async fn a_restart_does_not_take_a_push_at_its_word() {
    let farm = TriageFarm::to_fix(json!({
        "rework": {"run": COMMIT}, "push": {"stuck": true},
    }))
    .await;
    let run = farm.fixes(&run_settings(), json!([]), "Fix it.").await;
    farm.until_run_is_at("running", "push").await;
    wait_for(|| farm.prompts_of("push").len() == 1).await;
    let agent = farm.latest_run().await["stages"][1]["agents"][0].clone();
    let report = json!({"status": "done", "summary": "Pushed it."}).to_string();
    let file = format!("runs/{run}/agent-{agent}.report.json");
    std::fs::write(farm.data.path().join(file), report).unwrap();

    let stages = json!({"push": {"run": push()}});
    let scenario = TriageFarm::reviewed(drafted(&["kurokeita"]), &[], stages);
    let farm = farm.restarted(scenario);

    farm.until_run_is_at("paused", "push").await;
    let entries = farm.inbox_of(1).await;
    let body = entries[0]["body"].as_str().unwrap();
    assert!(body.contains(&format!("{BRANCH} lacks")), "{body}");
    assert_eq!(farm.command_of(run, "retry", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    assert_eq!(farm.on_remote(), farm.head_commit());
}

#[tokio::test]
async fn a_paused_rework_run_resumes_and_goes_on_through_its_later_stages() {
    let farm = TriageFarm::to_fix(json!({"rework": {"until": "/never"}})).await;
    let mut settings = run_settings();
    settings["reviewerCount"] = 1.into();
    let rows = json!([{"thread": {"id": "a"}}]);
    let run = farm.fixes(&settings, rows, "").await;
    wait_for(|| farm.prompts_of("rework").len() == 1).await;
    let base = farm.head_commit();
    let commit = ["commit", "-q", "--allow-empty", "-m", "before the pause"];
    git(&farm.worktree(), &commit);
    // The prompt of a resumed agent names no stage, so it gets the outcome beside the stages.
    let resumes = async |stages: Value| {
        // Only a session that began can go on.
        let stage = farm.latest_run().await["stages"]
            .as_array()
            .unwrap()
            .last()
            .cloned();
        let log = format!("../{run}/agent-{}.jsonl", stage.unwrap()["agents"][0]);
        let log = farm.run_file(&log);
        wait_for(|| std::fs::read_to_string(&log).is_ok_and(|l| l.contains("tool_result"))).await;
        assert_eq!(farm.command_of(run, "pause", &json!({})).await.0, 200);
        farm.until_run_is("paused").await;
        let mut scenario = TriageFarm::reviewed(drafted(&["kurokeita"]), &[], stages);
        scenario["claude"]["outcome"] = reworked(&json!([{"row": 1, "result": "fixed"}]));
        farm.host.script(&scenario);
        assert_eq!(farm.command_of(run, "retry", &json!({})).await.0, 200);
    };

    resumes(json!({"push": {"until": "/never"}})).await;
    farm.until_run_is_at("running", "push").await;
    wait_for(|| farm.prompts_of("push").len() == 1).await;
    git(&farm.worktree(), &["push", "-q", "origin", BRANCH]);
    resumes(json!({})).await;

    farm.until_run_is("finished").await;
    let through = ["rework", "review", "judge", "push", "summary"];
    assert_eq!(farm.reached().await, through);
    let review = farm.prompts_of("review").remove(0);
    assert!(review.contains(&format!("since the commit {base}")));
    let sessions = farm.host.calls("claude");
    let resumed = sessions
        .iter()
        .filter(|call| option_value(call, "--resume").is_some());
    assert_eq!(resumed.count(), 2);
    let left = farm.to_rework().await;
    assert_eq!(left["threads"][0], listed_thread("a", true));
}

#[tokio::test]
async fn fix_refuses_a_worktree_that_is_not_on_its_branch() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let by_hand = farm.push_by_hand();
    for (checkout, named) in [
        (&["checkout", "-q", "-b", "mine"][..], "mine"),
        (&["checkout", "-q", "--detach"], "no branch"),
    ] {
        git(&farm.worktree(), checkout);

        let (status, body) = farm.fix(&run_settings(), json!([]), "Fix it.").await;

        assert_eq!(status, 409, "{body}");
        let error = body["error"].as_str().unwrap();
        for part in [named, BRANCH, farm.worktree().to_str().unwrap()] {
            assert!(error.contains(part), "{part}: {error}");
        }
        assert_ne!(farm.head_commit(), by_hand);
    }
}

#[tokio::test]
async fn fix_says_what_keeps_the_worktree_from_the_commits_of_the_remote_branch() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let worktree = farm.worktree();
    let theirs = clone_with_origin(farm.remote.path().to_str());
    let theirs = theirs.path();
    git(theirs, &["fetch", "-q"]);
    git(theirs, &["checkout", "-q", BRANCH]);
    std::fs::write(theirs.join("notes.md"), "theirs").unwrap();
    git(theirs, &["add", "notes.md"]);
    git(theirs, &["commit", "-q", "-m", "theirs"]);
    git(theirs, &["push", "-q", "origin", BRANCH]);
    std::fs::write(worktree.join("notes.md"), "mine").unwrap();
    let refusal = async || {
        let (status, body) = farm.fix(&run_settings(), json!([]), "Fix it.").await;
        assert_eq!(status, 409, "{body}");
        let error = body["error"].as_str().unwrap().to_string();
        assert!(!error.contains("hint:"), "{error}");
        error
    };

    let error = refusal().await;
    assert!(error.contains("notes.md"), "{error}");
    assert!(!error.contains("Merge them"), "{error}");

    let commit = ["commit", "-q", "--allow-empty", "-m", "mine"];
    git(&worktree, &commit);
    let error = refusal().await;
    assert!(error.contains("Merge them"), "{error}");
}

#[tokio::test]
async fn a_move_goes_through_while_the_review_threads_cannot_be_read() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let mut scenario = TriageFarm::reviewed(drafted(&["kurokeita"]), &[], json!({}));
    scenario["gh"][0]["exit"] = 1.into();
    let write = format!("pr ready {PULL_REQUEST}");
    let args: Vec<_> = write.split(' ').collect();
    let calls = scenario["gh"].as_array_mut().unwrap();
    calls.push(json!({"args": args}));
    farm.host.script(&scenario);

    let (status, body) = farm.move_to("publish").await;

    assert_eq!(status, 200, "{body}");
    assert_eq!(farm.gh_writes(), [write]);
    farm.until_unresolved(2.into()).await;
}

/// What a Push agent runs.
fn push() -> String {
    format!("git push -q origin {BRANCH}")
}

impl TriageFarm {
    /// The drafted work item with the unresolved threads a and b. `stages` is for `working`.
    fn reviewed(mut facts: Value, writes: &[&str], stages: Value) -> Value {
        facts["labels"] = json!({"nodes": []});
        let threads = [review_thread("a", false), review_thread("b", false)];
        let mut scenario = triage_scenario(facts, writes, working(stages));
        let threads = review_threads(PULL_REQUEST, &[&threads]);
        scenario["gh"].as_array_mut().unwrap().insert(0, threads);
        scenario
    }

    fn script_rework(&self, stages: Value) {
        let scenario = TriageFarm::reviewed(drafted(&["kurokeita"]), &[], stages);
        self.host.script(&scenario);
    }

    /// Run 1 is over and opened the pull request. `stages` is for the runs after it.
    async fn to_fix(stages: Value) -> TriageFarm {
        let farm = TriageFarm::drafted(json!({"browserSkill": BROWSER_SKILL})).await;
        farm.script_rework(stages);
        farm.until_unresolved(2.into()).await;
        farm
    }

    async fn fix(&self, settings: &Value, rows: Value, instructions: &str) -> (u16, Value) {
        let body = json!({"settings": settings, "rows": rows, "instructions": instructions});
        self.start_run("rework", &body).await
    }

    /// Starts a rework run and returns its id.
    async fn fixes(&self, settings: &Value, rows: Value, instructions: &str) -> u64 {
        let (status, body) = self.fix(settings, rows, instructions).await;
        assert_eq!(status, 200, "{body}");
        body["run"].as_u64().unwrap()
    }

    fn on_remote(&self) -> String {
        git(self.remote.path(), &["rev-parse", BRANCH])
    }

    /// The run's branch gets a commit on the remote alone.
    fn push_by_hand(&self) -> String {
        let remote = self.remote.path();
        let tree = format!("{BRANCH}^{{tree}}");
        let commit = ["commit-tree", &tree, "-p", BRANCH, "-m", "by hand"];
        let commit = git(remote, &commit);
        git(
            remote,
            &["update-ref", &format!("refs/heads/{BRANCH}"), &commit],
        );
        commit
    }
}

#[tokio::test]
async fn a_rework_run_goes_only_through_the_stages_it_needs() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let nothing = found(json!([]));
    let to_fix = found(json!([scored("At 80", 80, "confirmed")]));
    for (commits, reviewers, judge, checks, between) in [
        (true, 0, &nothing, false, &["push"][..]),
        (true, 0, &nothing, true, &["final-browser-check", "push"]),
        (true, 1, &nothing, false, &["review", "judge", "push"]),
        (
            true,
            1,
            &to_fix,
            true,
            &["review", "judge", "fix", "final-browser-check", "push"],
        ),
        (false, 1, &to_fix, true, &[]),
    ] {
        let base = farm.head_commit();
        let run = if commits { COMMIT } else { "true" };
        farm.script_rework(
            json!({"rework": {"run": run}, "judge": judge, "push": {"run": push()}}),
        );
        let mut settings = run_settings();
        settings["reviewerCount"] = reviewers.into();
        settings["browserChecks"] = checks.into();

        farm.fixes(&settings, json!([]), "Fix the typo.").await;

        farm.until_run_is("finished").await;
        let expected = [&["rework"], between, &["summary"]].concat();
        assert_eq!(farm.reached().await, expected);
        assert_eq!(farm.on_remote(), farm.head_commit());
        assert_eq!(base != farm.head_commit(), commits);
        for stage in ["review", "judge"] {
            let of_the_run = format!("since the commit {base}");
            let prompt = farm.prompts_of(stage).pop();
            let named = prompt.is_some_and(|prompt| prompt.contains(&of_the_run));
            assert_eq!(named, between.contains(&stage), "{stage}");
        }
    }
    farm.until("drafted", false).await;
    assert!(farm.host.tracker_writes().is_empty());
    let left = farm.to_rework().await["findings"].take();
    assert_eq!(left.as_array().unwrap().len(), 1, "{left}");
    assert_eq!(left[0]["title"], "At 80");
    for prompt in farm.prompts_of("push") {
        assert!(prompt.contains(&format!("`git push origin {BRANCH}`")));
        assert!(!prompt.contains("pr create"), "{prompt}");
        assert!(prompt.contains(PULL_REQUEST), "{prompt}");
        assert!(prompt.contains("was merged or closed"), "{prompt}");
    }

    let setup = json!({"worktreeSetup": script_running(SETUP)});
    assert_eq!(farm.save_settings(setup).await.0, 200);
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    farm.fixes(&run_settings(), json!([]), "Once more.").await;
    farm.until_run_is("finished").await;
    assert_eq!(farm.reached().await, ["setup", "rework", "summary"]);
    assert_eq!(farm.on_remote(), farm.head_commit());
}

#[tokio::test]
async fn a_rework_run_gets_the_picked_rows_and_reports_what_became_of_each() {
    let judged = scored("Leaks", 60, "confirmed");
    let farm = TriageFarm::held(json!({
        "review": found(json!([finding("Leaks")])), "judge": found(json!([judged])),
        "draft-pr": {"run": push()},
    }))
    .await;
    farm.work_with_reviewers(1).await;
    farm.until_run_is("finished").await;
    let option = |label| json!({"label": label, "description": ""});
    let input = json!({"questions": [{"question": "a is about a race.", "header": "Row 2",
        "multiSelect": false, "options": [option("Fix"), option("Skip")]}]});
    let replay = farm.fake_file("details");
    let result = json!({"type": "result", "subtype": "success"});
    let lines = format!("{}\n{result}", request("ask", "AskUserQuestion", &input));
    std::fs::write(&replay, lines).unwrap();
    let results = json!([
        {"row": 1, "result": "failed", "reason": "It needs a new table."},
        {"row": 2, "result": "skipped", "reason": "The dev skipped it."},
        {"row": 3, "result": "fixed", "reason": "Closed.", "commit": "abc1234", "reply": "Done."},
    ]);
    let outcome = json!({"status": "done", "summary": "Fixed one.", "rows": results});
    farm.script_rework(json!({
        "rework": {"replay": replay, "asks": true, "run": COMMIT, "outcome": outcome},
        "push": {"run": push()},
    }));
    farm.until_unresolved(2.into()).await;

    let rows = json!([
        {"finding": {"run": 1, "number": 1}, "instruction": "Close it at the end."},
        {"thread": {"id": "a"}, "details": true},
        {"thread": {"id": "b"}},
    ]);
    let run = farm
        .fixes(&run_settings(), rows, "Keep the names short.")
        .await;

    let entries = farm.inbox_of(2).await;
    let question = entries.iter().find(|e| e["kind"] == "question").unwrap();
    assert_eq!(question["body"], "a is about a race.");
    assert_eq!(question["options"], input["questions"][0]["options"]);
    farm.until("drafted", true).await;
    assert_eq!(farm.latest_run().await["rework"], true);
    assert_eq!(farm.answer(question, &["Skip"]).await, 200);
    farm.until_run_is("finished").await;
    assert_eq!(farm.reached().await, ["rework", "push", "summary"]);
    let prompt = farm.prompts_of("rework").remove(0);
    for told in [
        "Close it at the end.",
        "Leaks goes wrong.",
        "a is wrong.",
        "\"details\":true",
        "Keep the names short.",
        "other people's words",
        BRANCH,
    ] {
        assert!(prompt.contains(told), "{told}: {prompt}");
    }
    assert!(!prompt.contains("What summary found."), "{prompt}");
    let summary = farm.prompts_of("summary").pop().unwrap();
    assert!(
        summary.contains("failed: It needs a new table."),
        "{summary}"
    );

    let left = farm.to_rework().await;
    assert_eq!(left["findings"][0]["title"], "Leaks", "{left}");
    let threads = json!([listed_thread("a", false), listed_thread("b", true)]);
    assert_eq!(left["threads"], threads);
    let agent = &farm.latest_run().await["stages"][0]["agents"][0];
    let file = format!("runs/{run}/agent-{agent}.outcome.json");
    let kept = std::fs::read_to_string(farm.data.path().join(file)).unwrap();
    let kept: Value = serde_json::from_str(&kept).unwrap();
    assert_eq!(kept["rows"], results);
}

#[tokio::test]
async fn a_rework_run_takes_over_a_remote_branch_that_moved_on_and_never_forces_one() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let by_hand = farm.push_by_hand();
    farm.fixes(&run_settings(), json!([]), "Look.").await;
    farm.until_run_is("finished").await;
    assert_eq!(farm.head_commit(), by_hand);
    let reached = farm.reached().await;
    assert_eq!(reached, ["rework", "summary"], "it is no commit of the run");

    let go = farm.fake_file("go");
    let blocked = json!({"status": "blocked", "summary": "The remote has a commit more."});
    let refused = format!("! {}", push());
    farm.script_rework(json!({
        "rework": {"run": COMMIT},
        "push": {"until": go, "run": refused, "outcome": blocked},
    }));
    let run = farm.fixes(&run_settings(), json!([]), "Fix it.").await;
    farm.until_run_is_at("running", "push").await;
    let in_between = farm.push_by_hand();
    std::fs::write(&go, "").unwrap();
    farm.until_run_is_at("paused", "push").await;
    assert_eq!(farm.on_remote(), in_between);
    let entries = farm.inbox_of(2).await;
    assert!(entries.iter().any(|e| e["reason"] == "blocked"));
    farm.stop_run(run).await;

    let mine = farm.head_commit();
    let (status, body) = farm.fix(&run_settings(), json!([]), "Again.").await;
    assert_eq!(status, 409, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("without a merge"), "{error}");
    assert!(error.contains(farm.worktree().to_str().unwrap()), "{error}");
    assert_eq!(farm.head_commit(), mine);
    assert_eq!(farm.latest_run().await["id"], run);

    let merge = ["pull", "-q", "--no-rebase", "--no-edit", "origin", BRANCH];
    git(&farm.worktree(), &merge);
    farm.script_rework(json!({"rework": {"run": COMMIT}, "push": {"run": push()}}));
    farm.fixes(&run_settings(), json!([]), "Again.").await;
    farm.until_run_is("finished").await;
    assert_eq!(farm.on_remote(), farm.head_commit());
}

#[tokio::test]
async fn a_rework_run_without_a_commit_pushes_what_an_earlier_one_left_unpushed() {
    let farm = TriageFarm::to_fix(json!({
        "rework": {"run": COMMIT}, "push": {"until": "/never"},
    }))
    .await;
    let run = farm.fixes(&run_settings(), json!([]), "Fix it.").await;
    farm.until_run_is_at("running", "push").await;
    farm.stop_run(run).await;
    assert_ne!(farm.on_remote(), farm.head_commit());
    farm.script_rework(json!({"push": {"run": push()}}));
    let mut settings = run_settings();
    settings["reviewerCount"] = 1.into();

    farm.fixes(&settings, json!([]), "Look.").await;

    farm.until_run_is("finished").await;
    assert_eq!(farm.reached().await, ["rework", "push", "summary"]);
    assert_eq!(farm.on_remote(), farm.head_commit());

    farm.fixes(&settings, json!([]), "Look again.").await;
    farm.until_run_is("finished").await;
    assert_eq!(farm.reached().await, ["rework", "summary"]);
}

#[tokio::test]
async fn an_outside_edit_stops_a_rework_run_and_keeps_its_work() {
    let taken = || TriageFarm::reviewed(drafted(&["someone-else"]), &[], json!({}));
    let done = || triage_scenario(closed("COMPLETED"), &[], json!({}));
    for paused in [false, true] {
        for over in [false, true] {
            let farm = TriageFarm::to_fix(json!({"rework": {"until": "/never"}})).await;
            let run = farm.fixes(&run_settings(), json!([]), "Fix it.").await;
            wait_for(|| farm.prompts_of("rework").len() == 1).await;
            if paused {
                let pause = farm.command_of(run, "pause", &json!({})).await;
                assert_eq!(pause.0, 200, "{pause:?}");
                farm.until_run_is("paused").await;
            }

            farm.host.script(&if over { done() } else { taken() });

            farm.until_run_is("stopped").await;
            if over {
                let notice = farm.teardown_notice().await;
                assert!(notice["body"].as_str().unwrap().contains("It is done."));
            } else {
                farm.stopped_outside("assigned to someone-else").await;
            }
            assert!(farm.worktree().exists() && farm.has_branch(BRANCH));
            assert!(farm.host.tracker_writes().is_empty());
        }
    }
}

#[tokio::test]
async fn a_paused_rework_run_does_not_go_on_with_a_work_item_that_someone_else_took() {
    let farm = TriageFarm::to_fix(json!({"rework": {"until": "/never"}})).await;
    let run = farm.fixes(&run_settings(), json!([]), "Fix it.").await;
    wait_for(|| farm.prompts_of("rework").len() == 1).await;
    assert_eq!(farm.command_of(run, "pause", &json!({})).await.0, 200);
    farm.until_run_is("paused").await;
    // No poll brings the new owner, only the dev's Refresh.
    let mut unlisted = TriageFarm::reviewed(drafted(&["someone-else"]), &[], json!({}));
    unlisted["gh"][1]["exit"] = 1.into();
    farm.host.script(&unlisted);
    poll_until(&farm.host, |p| p["status"] == "failed").await;
    let answer = farm.start_run("refresh", &json!({})).await;
    assert_eq!(answer.0, 200, "{answer:?}");

    let refused = farm.command_of(run, "retry", &json!({})).await;

    let why = json!({"error": "#41 is assigned to someone-else"});
    assert_eq!(refused, (409, why));
    farm.until_run_is("paused").await;
}

#[tokio::test]
async fn fix_refuses_what_a_rework_run_cannot_take() {
    let farm = TriageFarm::to_fix(json!({"rework": {"until": "/never"}})).await;
    let fix = async |rows: Value, text: &str| farm.fix(&run_settings(), rows, text).await;
    let finding = json!({"finding": {"run": 1, "number": 9}});
    for (rows, text, status) in [
        (json!([]), " ", 400),
        (json!([finding]), "", 409),
        (json!([{"thread": {"id": "zz"}}]), "", 409),
    ] {
        let (refused, body) = fix(rows, text).await;
        assert_eq!(refused, status, "{body}");
    }
    let someones = TriageFarm::reviewed(drafted(&["someone"]), &[], json!({}));
    let not_drafted = TriageFarm::held_scenario(json!({}));
    for (scenario, why) in [
        (someones, "assigned to someone"),
        (not_drafted, "pull request"),
    ] {
        farm.host.script(&scenario);
        let (status, body) = fix(json!([]), "Fix it.").await;
        assert_eq!(status, 409, "{body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains(why), "{error}");
    }
    assert_eq!(farm.latest_run().await["id"], 1);

    // Nobody's, after the Stop of the run that had claimed it.
    let nobodys = drafted(&[]);
    let stages = json!({"rework": {"until": "/never"}});
    let scenario = TriageFarm::reviewed(nobodys, &[CLAIM, RELEASE], stages);
    farm.host.script(&scenario);
    farm.until_unresolved(2.into()).await;
    let run = farm.fixes(&run_settings(), json!([]), "Fix it.").await;
    assert_eq!(fix(json!([]), "Fix it.").await.0, 409);
    farm.stop_run(run).await;
    farm.until("drafted", false).await;
    assert_eq!(farm.host.tracker_writes(), [CLAIM, RELEASE]);
    assert!(farm.worktree().exists());
}

#[tokio::test]
async fn a_rework_run_keeps_its_rows_in_the_line_and_its_commits_over_a_retry_and_a_restart() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let failed = json!({"status": "failed", "summary": "It broke."});
    let scenario = |rework: Value| {
        let stages = json!({"triage": {"until": "/never"}, "rework": rework,
            "push": {"run": push()}});
        let facts = drafted(&["kurokeita"]);
        beside(TriageFarm::reviewed(facts, &[], stages), 100..101)
    };
    let breaks = scenario(json!({"run": COMMIT, "outcome": failed}));
    farm.host.script(&breaks);
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    let rows = json!([{"thread": {"id": "a"}, "instruction": "Water it."}]);
    let run = farm.fixes(&run_settings(), rows, "").await;
    farm.until_run_is("waiting").await;
    farm.until("drafted", true).await;

    let farm = farm.restarted(breaks);

    farm.until_run_is_at("paused", "rework").await;
    let prompt = farm.prompts_of("rework").remove(0);
    assert!(prompt.contains("Water it."), "{prompt}");
    assert!(prompt.contains("a is wrong."), "{prompt}");

    farm.host.script(&scenario(json!({"stuck": true})));
    assert_eq!(farm.command_of(run, "retry", &json!({})).await.0, 200);
    farm.until_run_is_at("running", "rework").await;
    wait_for(|| farm.prompts_of("rework").len() == 2).await;
    let agent = farm.latest_run().await["stages"][0]["agents"][0].clone();
    let report = json!({"status": "done", "summary": "Fixed it."}).to_string();
    let file = format!("runs/{run}/agent-{agent}.report.json");
    std::fs::write(farm.data.path().join(file), report).unwrap();

    let farm = farm.restarted(scenario(json!({})));

    // The commit of the failed agent counts.
    farm.until_run_is_at("paused", "push").await;
    assert_eq!(farm.command_of(run, "continue", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    assert_eq!(farm.reached().await, ["rework", "push", "summary"]);
    assert_eq!(farm.on_remote(), farm.head_commit());
}

impl TriageFarm {
    /// Starts run 2, a rework run whose final browser check leaves a clip. Returns the `gh` call that
    /// posts it.
    async fn fixes_with_a_clip(&self, mut stages: Value) -> Value {
        self.put_run_file("walk.webm");
        let mut comment = self.clip_comment(&json!({}));
        let folder = self.data.path().join("runs/2");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("walk.webm"), CLIP).unwrap();
        let args = comment["args"].as_array_mut().unwrap();
        *args.last_mut().unwrap() = json!(folder.join("walk.webm").canonicalize().unwrap());
        stages["final-browser-check"] = clipped(&"walk.webm".into());
        let mut scenario = TriageFarm::reviewed(drafted(&["kurokeita"]), &[], stages);
        let args = json!({"gh": comment["args"]});
        scenario["gh"].as_array_mut().unwrap().push(comment);
        self.host.script(&scenario);
        let mut settings = run_settings();
        settings["browserChecks"] = true.into();
        assert_eq!(self.fixes(&settings, json!([]), "Fix it.").await, 2);
        args
    }
}

#[tokio::test]
async fn the_clip_of_a_rework_run_is_posted_after_its_push() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let go = farm.fake_file("go");
    let stages = json!({"rework": {"run": COMMIT}, "push": {"until": go, "run": push()}});

    let args = farm.fixes_with_a_clip(stages).await;

    farm.until_run_is_at("running", "push").await;
    assert!(farm.host.calls("gh").is_empty());
    std::fs::write(&go, "").unwrap();
    farm.until_run_is("finished").await;
    wait_for(|| !farm.host.calls("gh").is_empty()).await;
    assert_eq!(farm.host.calls("gh"), [args]);
}

#[tokio::test]
async fn a_rework_run_keeps_its_pull_request_when_the_project_gets_another_tracker_url() {
    let farm = TriageFarm::to_fix(json!({})).await;
    let go = farm.fake_file("go");
    let stages = json!({"rework": {"until": go, "run": COMMIT}, "push": {"run": push()}});
    let args = farm.fixes_with_a_clip(stages).await;
    wait_for(|| farm.prompts_of("rework").len() == 1).await;

    let widgets = json!({"trackerUrl": "https://github.com/acme/widgets"});
    assert_eq!(farm.save_settings(widgets).await.0, 200);
    std::fs::write(&go, "").unwrap();

    wait_for(|| farm.host.calls("gh").contains(&args)).await;
    wait_for(|| farm.prompts_of("summary").len() == 2).await;
    for stage in ["push", "summary"] {
        let prompt = farm.prompts_of(stage).pop().unwrap();
        assert!(prompt.contains(PULL_REQUEST), "{stage}: {prompt}");
    }
}

#[tokio::test]
async fn a_rework_run_on_azure_devops_claims_and_pushes_and_moves_no_state() {
    let seed = azure_seed("Committed", "", "me");
    let link = format!("{AZURE_URL}/_git/agents-farm/pullrequest/1");
    let opened = json!({"status": "done", "summary": "Opened.", "pullRequest": link});
    let push = format!("git push -q origin {SEED_BRANCH}");
    let claude = working(json!({
        "draft-pr": {"outcome": opened, "run": push},
        "rework": {"run": COMMIT}, "push": {"run": push},
    }));
    let runs = AzureRuns::start(azure_run_scenario(&seed, &[], &claude)).await;
    assert_eq!(runs.command("work", &run_settings()).await.0, 200);
    runs.until_run_is("finished").await;
    let first = git(runs.remote.path(), &["rev-parse", SEED_BRANCH]);
    let nobodys = with_pull_request(azure_seed("New", "", ""), 1);
    let claimed = with_rev(azure_seed("New", "", "me"), 4);
    let claim = ["--assigned-to", "me"];
    let mut scenario = azure_run_scenario(&nobodys, &[az_update(&claim, &claimed)], &claude);
    let comment = json!({"id": 1, "author": {"displayName": "Dev Two"}, "content": "Too slow.",
        "commentType": "text"});
    let threads = json!([{"id": 1, "status": "active", "isDeleted": false,
        "threadContext": null, "comments": [comment]}]);
    let calls = scenario["az"].as_array_mut().unwrap();
    calls.insert(0, azure_threads(&threads));
    runs.farm.host.script(&scenario);
    let unresolved = |p: &Value| item(p, 1).unwrap()["unresolvedThreads"] == 1;
    poll_until(&runs.farm.host, unresolved).await;

    let rows = json!([{"thread": {"id": "1"}}]);
    let body = json!({"settings": run_settings(), "rows": rows, "instructions": ""});
    let (status, body) = runs.command("rework", &body).await;

    assert_eq!(status, 200, "{body}");
    runs.until_run_is("finished").await;
    assert_eq!(runs.writes(), [json!(["--id", "1", claim[0], claim[1]])]);
    assert_ne!(git(runs.remote.path(), &["rev-parse", SEED_BRANCH]), first);
    let prompts = runs.prompts().split_off(STAGES.len());
    assert_eq!(prompts.len(), 3);
    assert!(prompts[0].contains("Too slow."), "{}", prompts[0]);
    let agent = &runs.farm.host.calls("claude")[STAGES.len() + 1];
    let commands = commands_in(&prompts[1]);
    assert!(commands.contains(&&*format!("git push origin {SEED_BRANCH}")));
    for command in commands {
        assert!(!command.contains("pr create"), "{command}");
        assert!(!is_denied(agent, command), "{command}");
    }
}

/// The open Proposed replies, once there are `count`.
async fn proposed(host: &Host, count: usize) -> Vec<Value> {
    let replies = |snapshot: &Value| -> Vec<Value> {
        let entries = snapshot["inbox"].as_array().unwrap().iter();
        entries.filter(|e| e["kind"] == "reply").cloned().collect()
    };
    replies(&snapshot_until(host, |s| replies(s).len() == count).await)
}

/// `action` is post or skip.
async fn act_on(host: &Host, entry: &Value, action: &str, text: &str) -> (u16, Value) {
    let path = format!("/api/inbox/{}/{action}", entry["id"]);
    send(reqwest::Method::POST, host, &path, &json!({"reply": text})).await
}

/// The `gh` call that posts in the review thread `id`.
fn gh_reply(id: &str) -> Value {
    let query = include_str!("../src/github_reply.graphql");
    let (query, thread) = (format!("query={query}"), format!("thread={id}"));
    json!({"args": ["api", "graphql", "-f", query, "-f", thread, "-F", "body=@-"]})
}

fn fixed_with(reply: &str) -> Value {
    json!({"row": 1, "result": "fixed", "reply": reply})
}

const THREAD_A: &str = r#"[{"thread": {"id": "a"}}]"#;

/// What a shell or `gh` could take for its own.
const EDITED: &str = "@/etc/hosts \"$(id)\" `id`\n\n- 'done' \u{e6}\n";

impl TriageFarm {
    /// A run fixed the thread a, and its commit is on the remote branch.
    async fn with_a_reply() -> (TriageFarm, Value) {
        let results = json!([fixed_with("Closed it.")]);
        let farm = TriageFarm::to_fix(json!({
            "rework": {"run": COMMIT, "outcome": reworked(&results)},
            "push": {"run": push()},
        }))
        .await;
        farm.fixes_a().await;
        farm.until_run_is("finished").await;
        let reply = proposed(&farm.host, 1).await.remove(0);
        (farm, reply)
    }

    async fn fixes_a(&self) -> u64 {
        let rows = serde_json::from_str(THREAD_A).unwrap();
        self.fixes(&run_settings(), rows, "").await
    }

    /// `gh` answers a post in the thread a with `answer`.
    fn script_reply(&self, answer: Value) {
        self.host.script(&TriageFarm::replying(answer));
    }

    fn replying(answer: Value) -> Value {
        let mut scenario = TriageFarm::reviewed(drafted(&["kurokeita"]), &[], json!({}));
        let mut call = gh_reply("a");
        let answer = answer.as_object().unwrap().clone();
        call.as_object_mut().unwrap().extend(answer);
        scenario["gh"].as_array_mut().unwrap().push(call);
        scenario
    }

    async fn posts(&self, count: usize) -> Vec<Value> {
        wait_for(|| self.host.calls("gh").len() >= count).await;
        let calls = self.host.calls("gh");
        assert_eq!(calls.len(), count, "{calls:?}");
        calls.iter().map(|call| call["input"].clone()).collect()
    }
}

#[tokio::test]
async fn each_thread_that_a_pushed_rework_run_fixed_gets_one_reply_that_the_dev_edits_and_posts() {
    let farm = with_a_parked_finding(json!({})).await;
    let go = farm.fake_file("go");
    let results = json!([
        {"row": 1, "result": "fixed", "reply": "Of a finding."},
        {"row": 2, "result": "fixed", "reply": "Closed it."},
        {"row": 3, "result": "failed", "reply": "Of a failed row."},
    ]);
    farm.script_rework(json!({
        "rework": {"run": COMMIT, "outcome": reworked(&results)},
        "push": {"until": go, "run": push()},
    }));
    let mut rows: Value = serde_json::from_str(FINDING_AND_THREAD).unwrap();
    let b = json!({"thread": {"id": "b"}});
    rows.as_array_mut().unwrap().push(b);

    let run = farm.fixes(&run_settings(), rows, "").await;

    farm.until_run_is_at("running", "push").await;
    proposed(&farm.host, 0).await;
    std::fs::write(&go, "").unwrap();
    farm.until_run_is("finished").await;
    let mut reply = proposed(&farm.host, 1).await.remove(0);
    let entry = reply.as_object_mut().unwrap();
    assert!(entry.remove("createdAt").unwrap().is_i64());
    let expected = json!({
        "id": reply["id"], "kind": "reply", "project": 1, "workItem": TRIAGED, "run": run,
        "stage": "rework", "agent": null, "title": "Proposed reply on src/poll.rs:12",
        "body": "a is wrong.", "url": format!("{PULL_REQUEST}#discussion_a"),
        "reply": "Closed it.", "mayBePosted": false,
    });
    assert_eq!(reply, expected);

    farm.script_reply(json!({}));
    let (status, body) = act_on(&farm.host, &reply, "post", EDITED).await;

    assert_eq!(status, 200, "{body}");
    proposed(&farm.host, 0).await;
    assert_eq!(farm.posts(1).await, [EDITED]);
    let again = act_on(&farm.host, &reply, "post", EDITED).await;
    assert_eq!(again.0, 409, "{again:?}");
    assert_eq!(farm.posts(1).await, [EDITED]);
}

#[tokio::test]
async fn a_reply_that_is_not_posted_stays_and_says_why_until_the_dev_skips_it() {
    let (farm, reply) = TriageFarm::with_a_reply().await;
    farm.script_reply(json!({"exit": 1, "stderr": "gh: Could not resolve to a node"}));

    let refused = act_on(&farm.host, &reply, "post", "Mine.").await;

    let why = json!({"error": "gh: Could not resolve to a node"});
    assert_eq!(refused, (502, why));
    // An error says nothing about whether the tracker took the reply before it.
    let mut doubtful = reply.clone();
    doubtful["mayBePosted"] = true.into();
    assert_eq!(proposed(&farm.host, 1).await[0], doubtful);
    let blank = act_on(&farm.host, &reply, "post", " \n").await;
    assert_eq!(blank.0, 400, "{blank:?}");

    std::fs::write(farm.fake_file(".env"), "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
    let off = act_on(&farm.host, &reply, "post", "Mine.").await;
    assert_eq!(off, (409, json!({"error": "Tracker writes are off"})));
    assert_eq!(proposed(&farm.host, 1).await[0], doubtful);

    // Neither Dismiss nor a skip of a Notice takes the place of the other.
    assert_eq!(act_on(&farm.host, &reply, "dismiss", "").await.0, 409);
    let snapshot = snapshot_until(&farm.host, |_| true).await;
    let mut entries = snapshot["inbox"].as_array().unwrap().iter();
    let notice = entries.find(|e| e["kind"] == "notice").unwrap();
    assert_eq!(act_on(&farm.host, notice, "skip", "").await.0, 409);
    assert_eq!(act_on(&farm.host, &reply, "skip", "").await.0, 200);
    proposed(&farm.host, 0).await;
    assert_eq!(farm.posts(1).await, ["Mine."]);
}

#[tokio::test]
async fn a_reply_that_is_on_its_way_takes_no_second_post_and_no_skip() {
    let (farm, reply) = TriageFarm::with_a_reply().await;
    let go = farm.fake_file("go");
    farm.script_reply(json!({"until": go}));
    let first = act_on(&farm.host, &reply, "post", "First.");
    let others = async {
        farm.posts(1).await;
        for (action, text) in [("post", "First."), ("post", "Second."), ("skip", "")] {
            let refused = act_on(&farm.host, &reply, action, text).await;
            assert_eq!(refused.0, 409, "{refused:?}");
        }
        std::fs::write(&go, "").unwrap();
    };

    let ((status, body), ()) = tokio::join!(first, others);

    assert_eq!(status, 200, "{body}");
    proposed(&farm.host, 0).await;
    assert_eq!(farm.posts(1).await, ["First."]);
}

#[tokio::test]
async fn a_closed_browser_tab_does_not_cut_off_the_post_of_a_reply() {
    let (farm, reply) = TriageFarm::with_a_reply().await;
    let go = farm.fake_file("go");
    farm.script_reply(json!({"until": go}));
    {
        let mut post = std::pin::pin!(act_on(&farm.host, &reply, "post", "Mine."));
        tokio::select! {
            answer = &mut post => panic!("{answer:?}"),
            _ = farm.posts(1) => {}
        }
    }

    std::fs::write(&go, "").unwrap();

    proposed(&farm.host, 0).await;
}

#[tokio::test]
async fn a_reply_whose_post_a_restart_cut_off_says_so_and_is_not_posted_unasked() {
    let (farm, reply) = TriageFarm::with_a_reply().await;
    farm.script_reply(json!({"until": farm.fake_file("go")}));
    tokio::select! {
        answer = act_on(&farm.host, &reply, "post", "Mine.") => panic!("{answer:?}"),
        _ = farm.posts(1) => {}
    }

    let fails = json!({"exit": 1, "stderr": "gh: HTTP 502"});
    let farm = farm.restarted(TriageFarm::replying(fails));

    let mut doubtful = reply.clone();
    doubtful["mayBePosted"] = true.into();
    assert_eq!(proposed(&farm.host, 1).await[0], doubtful);
    farm.until("drafted", false).await;
    assert!(farm.host.calls("gh").is_empty());

    // The one before can still have got through.
    assert_eq!(act_on(&farm.host, &reply, "post", "Mine.").await.0, 502);
    assert_eq!(proposed(&farm.host, 1).await[0], doubtful);
    farm.script_reply(json!({}));
    assert_eq!(act_on(&farm.host, &reply, "post", "Mine.").await.0, 200);
    proposed(&farm.host, 0).await;
}

#[tokio::test]
async fn a_new_reply_takes_the_place_of_the_unsent_one_in_the_same_thread() {
    let (farm, old) = TriageFarm::with_a_reply().await;
    let results = json!([fixed_with("Closed it for good.")]);
    let stages = json!({
        "rework": {"run": COMMIT, "outcome": reworked(&results)},
        "push": {"run": push()},
    });
    let mut scenario = TriageFarm::reviewed(drafted(&["kurokeita"]), &[], stages);
    // Its first comment is deleted, and the thread takes its link from the next one.
    let mut thread = review_thread("a", false);
    let comments = thread["comments"]["nodes"].as_array_mut().unwrap();
    comments.remove(0);
    let threads = review_threads(PULL_REQUEST, &[&[thread]]);
    scenario["gh"].as_array_mut().unwrap().insert(0, threads);
    farm.host.script(&scenario);
    farm.until_unresolved(1.into()).await;

    farm.fixes_a().await;

    farm.until_run_is("finished").await;
    let new = proposed(&farm.host, 1).await.remove(0);
    assert_eq!(new["reply"], "Closed it for good.");
    assert_ne!(new["id"], old["id"]);
    assert_ne!(new["url"], old["url"]);
    assert_eq!(act_on(&farm.host, &old, "post", "Old.").await.0, 409);

    // A later push proposes nothing again.
    assert_eq!(act_on(&farm.host, &new, "skip", "").await.0, 200);
    farm.script_rework(json!({"rework": {"run": COMMIT}, "push": {"run": push()}}));
    farm.fixes(&run_settings(), json!([]), "Once more.").await;
    farm.until_run_is("finished").await;
    proposed(&farm.host, 0).await;
}

#[tokio::test]
async fn the_replies_of_a_run_without_a_push_come_with_the_push_that_takes_its_commits_along() {
    let results = json!([fixed_with("Closed it.")]);
    let farm = TriageFarm::to_fix(json!({
        "rework": {"run": COMMIT, "outcome": reworked(&results)},
        "push": {"outcome": {"status": "done", "summary": "Pushed."}},
    }))
    .await;
    let run = farm.fixes_a().await;
    farm.until_run_is_at("paused", "push").await;
    proposed(&farm.host, 0).await;
    farm.stop_run(run).await;
    farm.script_rework(json!({"push": {"run": push()}}));

    farm.fixes(&run_settings(), json!([]), "Look.").await;

    farm.until_run_is("finished").await;
    let reply = proposed(&farm.host, 1).await.remove(0);
    assert_eq!(
        (&reply["run"], &reply["reply"]),
        (&json!(run), &json!("Closed it."))
    );
}

#[tokio::test]
async fn a_thread_that_is_reported_as_fixed_without_a_commit_gets_no_reply() {
    let results = json!([fixed_with("Closed it.")]);
    let farm = TriageFarm::to_fix(json!({"rework": {"run": COMMIT}, "push": {"until": "/never"}}));
    let farm = farm.await;
    let run = farm.fixes(&run_settings(), json!([]), "Fix it.").await;
    farm.until_run_is_at("running", "push").await;
    farm.stop_run(run).await;
    farm.script_rework(json!({
        "rework": {"outcome": reworked(&results)}, "push": {"run": push()},
    }));

    farm.fixes_a().await;

    farm.until_run_is("finished").await;
    assert_eq!(farm.reached().await, ["rework", "push", "summary"]);
    proposed(&farm.host, 0).await;
}

#[tokio::test]
async fn a_push_that_got_done_while_the_factory_was_down_brings_its_replies_once() {
    let results = json!([fixed_with("Closed it.")]);
    let farm = TriageFarm::to_fix(json!({
        "rework": {"run": COMMIT, "outcome": reworked(&results)},
        "push": {"stuck": true},
    }))
    .await;
    let run = farm.fixes_a().await;
    farm.until_run_is_at("running", "push").await;
    wait_for(|| farm.prompts_of("push").len() == 1).await;
    git(&farm.worktree(), &["push", "-q", "origin", BRANCH]);
    let agent = farm.latest_run().await["stages"][1]["agents"][0].clone();
    let report = json!({"status": "done", "summary": "Pushed it."}).to_string();
    let file = format!("runs/{run}/agent-{agent}.report.json");
    std::fs::write(farm.data.path().join(file), report).unwrap();

    let farm = farm.restarted(TriageFarm::replying(json!({})));

    farm.until_run_is_at("paused", "summary").await;
    let reply = proposed(&farm.host, 1).await.remove(0);
    assert_eq!(act_on(&farm.host, &reply, "skip", "").await.0, 200);
    let farm = farm.restarted(TriageFarm::replying(json!({})));
    assert_eq!(farm.command_of(run, "continue", &json!({})).await.0, 200);
    farm.until_run_is("finished").await;
    proposed(&farm.host, 0).await;
}

#[tokio::test]
async fn an_unsent_reply_outlives_a_restart_and_its_transcripts_but_not_its_project() {
    let (farm, reply) = TriageFarm::with_a_reply().await;
    assert_eq!(farm.delete_transcripts().await.0, 200);

    let farm = farm.restarted(TriageFarm::replying(json!({"exit": 1, "stderr": "no"})));

    assert_eq!(proposed(&farm.host, 1).await[0], reply);
    let posted = act_on(&farm.host, &reply, "post", "Mine.").await;
    assert_eq!(
        posted,
        (502, json!({"error": "no"})),
        "it still knows where to post"
    );

    let clone = farm.clone.path();
    let worktree = farm.worktree();
    git(
        clone,
        &["worktree", "remove", "--force", worktree.to_str().unwrap()],
    );
    poll_until(&farm.host, |poll| poll["removalBlockers"] == json!([])).await;
    let (status, body) = remove(&farm.host, 1).await;
    assert_eq!(status, 200, "{body}");
    proposed(&farm.host, 0).await;
    assert_eq!(farm.posts(1).await, ["Mine."]);
}

/// The `az` call that posts `text` in thread 1 of pull request 1.
fn azure_reply(text: &str) -> Value {
    let args = ["devops", "invoke", "--area", "git"];
    let comments = [
        "--resource",
        "pullRequestThreadComments",
        "--api-version",
        "7.1",
    ];
    let route = ["--route-parameters", "project=agents-farm"];
    let of_thread = ["repositoryId=agents-farm", "pullRequestId=1", "threadId=1"];
    let args = [&args[..], &comments, &route, &of_thread].concat();
    let comment = json!({"parentCommentId": 1, "content": text, "commentType": "text"});
    az_call(&args, comment, &json!({"id": 2}))
}

#[tokio::test]
async fn a_reply_goes_into_its_azure_devops_thread_and_changes_nothing_else_there() {
    let seed = with_pull_request(azure_seed("Committed", "", "me"), 1);
    let link = format!("{AZURE_URL}/_git/agents-farm/pullrequest/1");
    let opened = json!({"status": "done", "summary": "Opened.", "pullRequest": link});
    let push = format!("git push -q origin {SEED_BRANCH}");
    let results = json!([fixed_with("Closed it.")]);
    let claude = working(json!({
        "draft-pr": {"outcome": opened, "run": push},
        "rework": {"run": COMMIT, "outcome": reworked(&results)}, "push": {"run": push},
    }));
    let start = azure_run_scenario(&azure_seed("Committed", "", "me"), &[], &claude);
    let runs = AzureRuns::start(start).await;
    assert_eq!(runs.command("work", &run_settings()).await.0, 200);
    runs.until_run_is("finished").await;
    let comment = json!({"id": 1, "author": {"displayName": "Dev Two"}, "content": "Too slow.",
        "commentType": "text"});
    let threads = json!([{"id": 1, "status": "active", "isDeleted": false,
        "threadContext": null, "comments": [comment]}]);
    let host = &runs.farm.host;
    let script = |answer: Option<Value>| {
        let mut scenario = azure_run_scenario(&seed, &[], &claude);
        let calls = scenario["az"].as_array_mut().unwrap();
        calls.insert(0, azure_threads(&threads));
        calls.extend(answer);
        host.script(&scenario);
    };
    script(None);
    poll_until(host, |p| item(p, 1).unwrap()["unresolvedThreads"] == 1).await;
    let rows = json!([{"thread": {"id": "1"}}]);
    let body = json!({"settings": run_settings(), "rows": rows, "instructions": ""});
    assert_eq!(runs.command("rework", &body).await.0, 200);
    runs.until_run_is("finished").await;
    let reply = proposed(host, 1).await.remove(0);
    assert_eq!(reply["title"], "Proposed reply on the pull request");
    assert_eq!(reply["body"], "Too slow.");
    assert_eq!(reply["url"], format!("{link}?discussionId=1"));

    let env = runs.fake_file(".env");
    std::fs::write(&env, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
    let off = act_on(host, &reply, "post", EDITED).await;
    assert_eq!(off, (409, json!({"error": "Tracker writes are off"})));
    std::fs::remove_file(env).unwrap();
    assert_eq!(proposed(host, 1).await[0], reply);
    assert!(host.calls("az").is_empty());

    let mut refused = azure_reply(EDITED);
    refused["exit"] = 1.into();
    refused["stderr"] = "TF401027: You need the Git permission.".into();
    script(Some(refused));
    let (status, body) = act_on(host, &reply, "post", EDITED).await;
    assert_eq!(status, 502, "{body}");
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("TF401027"), "{error}");
    assert_eq!(proposed(host, 1).await[0]["mayBePosted"], true);

    script(Some(azure_reply(EDITED)));
    let (status, body) = act_on(host, &reply, "post", EDITED).await;
    assert_eq!(status, 200, "{body}");
    proposed(host, 0).await;
    let calls = host.calls("az");
    assert_eq!(calls.len(), 2, "{calls:?}");
    for call in calls {
        assert_eq!(call["az"], azure_reply(EDITED)["args"]);
        assert_eq!(call["input"], azure_reply(EDITED)["stdin"]);
    }
}

#[tokio::test]
async fn unresolved_azure_devops_comment_threads_outlive_a_failed_read() {
    let seed = azure_seed("Committed", "", "me");
    let link = format!("{AZURE_URL}/_git/agents-farm/pullrequest/1");
    let opened = json!({"status": "done", "summary": "Opened.", "pullRequest": link});
    let claude = working(json!({"draft-pr": {"outcome": opened}}));
    let runs = AzureRuns::start(azure_run_scenario(&seed, &[], &claude)).await;
    assert_eq!(runs.command("work", &run_settings()).await.0, 200);
    runs.until_run_is("finished").await;

    let comment = |kind: &str, text: &str| json!({"id": 1, "author": {"displayName": "Dev Two"}, "content": text, "commentType": kind});
    let deleted = json!({"id": 2, "author": {"displayName": "Dev Two"}, "commentType": "text",
        "isDeleted": true});
    let at = |side: &str| json!({"filePath": "/src/pump.ts", side: {"line": 4, "offset": 1}});
    let thread = |id: i64, status: &str| {
        json!({"id": id, "status": status, "isDeleted": false, "threadContext": null,
            "comments": [comment("text", "Why?")]})
    };
    let mut on_a_line = thread(1, "active");
    on_a_line["threadContext"] = at("rightFileStart");
    on_a_line["comments"] = json!([comment("text", "Too slow."), deleted]);
    let mut on_a_removed_line = thread(2, "pending");
    on_a_removed_line["threadContext"] = at("leftFileStart");
    let mut gone = thread(3, "active");
    gone["isDeleted"] = true.into();
    let of_the_system = json!({"id": 4, "isDeleted": false, "threadContext": null,
        "comments": [comment("system", "Dev Two pushed.")]});
    let mut threads = vec![on_a_line, on_a_removed_line, gone, of_the_system];
    threads.push(thread(5, "active"));
    let resolved = ["fixed", "wontFix", "closed", "byDesign"];
    threads.extend((6..).zip(resolved).map(|(id, status)| thread(id, status)));
    let show = |answer: Value| {
        let mut scenario = azure_run_scenario(&with_pull_request(seed.clone(), 1), &[], &claude);
        scenario["az"].as_array_mut().unwrap().insert(0, answer);
        runs.farm.host.script(&scenario);
    };
    show(azure_threads(&json!(threads)));

    let unresolved = |poll: &Value| item(poll, 1).unwrap()["unresolvedThreads"].clone();
    let poll = poll_until(&runs.farm.host, |p| unresolved(p) == 3).await;
    assert_eq!(poll["status"], "ok");
    let row = |id: i64, file: Value, line: Value, text: &str| {
        json!({"id": id.to_string(), "url": format!("{link}?discussionId={id}"), "file": file,
            "line": line, "comments": [{"author": "Dev Two", "body": text}], "addressed": false})
    };
    let listed = json!([
        row(1, "src/pump.ts".into(), 4.into(), "Too slow."),
        row(2, "src/pump.ts".into(), 4.into(), "Why?"),
        row(5, Value::Null, Value::Null, "Why?"),
    ]);
    let path = "/api/projects/1/work-items/1/rework";
    let rows = async || {
        let answer = send(reqwest::Method::GET, &runs.farm.host, path, &json!({})).await;
        answer.1["threads"].clone()
    };
    assert_eq!(rows().await, listed);

    let mut failing = azure_threads(&json!([]));
    failing["exit"] = 1.into();
    show(failing);

    let poll = poll_until(&runs.farm.host, |p| p["status"] == "failed").await;
    assert_eq!(unresolved(&poll), 3);
    assert_eq!(rows().await, listed);
}

async fn threads_tab(host: &Host, number: u64) -> (u16, Value) {
    let path = format!("/api/projects/1/work-items/{number}/threads");
    send(reqwest::Method::GET, host, &path, &json!({})).await
}

#[tokio::test]
async fn the_threads_tab_gets_all_comments_and_threads_from_github() {
    let link = format!("https://github.com/kurokeita/agents_farm/issues/{TRIAGED}#issuecomment");
    let comment = |id: i64, author: Value| json!({"url": format!("{link}-{id}"), "body": format!("Comment {id}"), "author": author});
    let someone = json!({"login": "someone"});
    let pages = [
        [comment(1, someone.clone()), comment(2, Value::Null)],
        [comment(3, someone.clone()), comment(4, someone)],
    ]
    .map(|nodes| {
        let comments = json!({"pageInfo": {}, "nodes": nodes});
        json!({"data": {"viewer": {"login": "kurokeita"},
            "repository": {"issue": {"comments": comments}}}})
    });
    let comments = json!({
        "args": ["api", "graphql", "--paginate", "--slurp", "-F", format!("number={TRIAGED}"),
                 "-f", "owner=kurokeita", "-f", "name=agents_farm",
                 "-f", "operationName=IssueComments", "-f", format!("query={ISSUES_QUERY}")],
        "stdout": json!(pages).to_string(),
    });
    let mut long = review_thread("b", false);
    long["comments"]["totalCount"] = 102.into();
    let first_page = [review_thread("a", true), long];
    let open = review_threads(PULL_REQUEST, &[&first_page, &[review_thread("c", false)]]);
    let merged_link = "https://github.com/acme/widgets/pull/5";
    let mut merged = review_threads(merged_link, &[]);
    merged["args"][5] = "number=5".into();
    merged["args"][7] = "owner=acme".into();
    merged["args"][9] = "name=widgets".into();
    merged["stderr"] = "gh: Could not resolve to a Repository".into();
    merged["exit"] = 1.into();
    let mut facts = drafted(&["kurokeita"]);
    let linked = &mut facts["closedByPullRequestsReferences"]["nodes"];
    linked.as_array_mut().unwrap().push(
        json!({"isDraft": false, "state": "MERGED", "url": merged_link, "headRefOid": "abc"}),
    );
    let mut scenario = triage_scenario(facts, &[], json!({}));
    let show = |scenario: &mut Value, answer: &Value| {
        scenario["gh"]
            .as_array_mut()
            .unwrap()
            .insert(0, answer.clone());
    };
    for answer in [&comments, &open, &merged] {
        show(&mut scenario, answer);
    }
    let data = tempfile::tempdir().unwrap();
    let host = Host::start_with(data.path(), scenario.clone());
    let _clone = add_this_repo(&host).await;
    poll_until(&host, |p| p["status"] == "ok").await;

    let (status, read) = threads_tab(&host, TRIAGED).await;

    assert_eq!(status, 200, "{read}");
    let listed = |id: i64, author: &str| {
        json!({"url": format!("{link}-{id}"), "author": author,
        "body": format!("Comment {id}"), "format": "markdown"})
    };
    let all = [
        listed(1, "someone"),
        listed(2, "ghost"),
        listed(3, "someone"),
        listed(4, "someone"),
    ];
    assert_eq!(read["comments"], json!({"read": all}));
    let thread = |id: &str, resolved: bool, unread: i64| {
        let mut thread = listed_thread(id, false);
        thread.as_object_mut().unwrap().remove("addressed");
        thread["resolved"] = resolved.into();
        thread["unread"] = unread.into();
        thread
    };
    let threads = [
        thread("a", true, 0),
        thread("b", false, 100),
        thread("c", false, 0),
    ];
    let [open_one, merged_one] = &read["pullRequests"].as_array().unwrap()[..] else {
        panic!("{read}");
    };
    assert_eq!(open_one, &json!({"url": PULL_REQUEST, "read": threads}));
    assert_eq!(merged_one["url"], merged_link);
    let error = merged_one["error"].as_str().unwrap();
    assert!(error.contains("Could not resolve"), "{error}");

    let mut refused = comments;
    refused["stderr"] = "gh: HTTP 502".into();
    refused["exit"] = 1.into();
    show(&mut scenario, &refused);
    host.script(&scenario);
    let (_, read) = threads_tab(&host, TRIAGED).await;
    let error = read["comments"]["error"].as_str().unwrap();
    assert!(error.contains("HTTP 502"), "{error}");
    assert_eq!(read["pullRequests"][0]["read"], json!(threads));

    assert_eq!(threads_tab(&host, 9999).await.0, 404);
}

#[tokio::test]
async fn the_threads_tab_gets_all_comments_and_threads_from_azure_devops() {
    let author = json!({"displayName": "Dev Two"});
    let comment = |id: i64, format: &str, text: &str| {
        json!({"id": id, "text": text, "format": format,
        "createdBy": author, "isDeleted": false})
    };
    let page = |token: &[&str], answer: Value| {
        let options = [&["workItemId=1", "--query-parameters", "order=asc"], token].concat();
        let mut call = az_invoke("comments", &options, Value::Null, &answer);
        call["args"][7] = "7.1-preview".into();
        call
    };
    let mut gone = comment(2, "html", "Gone");
    gone["isDeleted"] = true.into();
    let first = json!({"comments": [comment(1, "html", "<p>Old</p>"), gone],
        "continuationToken": "a=b"});
    let last = json!({"comments": [comment(3, "Markdown", "Say `&quot;`")],
        "continuationToken": ""});
    let said =
        |kind: &str| json!([{"id": 1, "author": author, "content": "Why?", "commentType": kind}]);
    let thread = |id: i64, status: Value, kind: &str| {
        json!({"id": id, "status": status, "isDeleted": false, "threadContext": null,
            "comments": said(kind)})
    };
    let mut deleted = thread(1, "active".into(), "text");
    deleted["isDeleted"] = true.into();
    let mut threads = vec![deleted, thread(2, Value::Null, "system")];
    let statuses = [
        "active", "pending", "fixed", "wontFix", "closed", "byDesign",
    ];
    threads.extend(
        (3..)
            .zip(statuses)
            .map(|(id, s)| thread(id, s.into(), "text")),
    );

    // Active in the first round, and completed in the second: a poll no longer lists it.
    for is_open in [true, false] {
        let mut recorded = with_pull_request(azure_seed("Committed", "", "me"), 1);
        let active = json!([{"pullRequestId": 1, "isDraft": true}]);
        recorded["prs"] = if is_open { active } else { json!([]) };
        let mut scenario = azure_run_scenario(&recorded, &[], &json!({}));
        let pages = [
            page(&[], first.clone()),
            page(&["continuationToken=a=b"], last.clone()),
        ];
        let show = |scenario: &mut Value, answers: &[Value]| {
            let az = scenario["az"].as_array_mut().unwrap();
            az.splice(0..0, answers.iter().cloned());
        };
        show(&mut scenario, &pages);
        show(&mut scenario, &[azure_threads(&json!(threads))]);
        let farm = AzureFarm::start(scenario.clone(), 100).await;
        poll_until(&farm.host, |p| p["status"] == "ok").await;

        let (status, read) = threads_tab(&farm.host, 1).await;

        assert_eq!(status, 200, "{read}");
        let url = format!("{AZURE_URL}/_workitems/edit/1");
        let listed = |format: &str, body: &str| {
            json!({"url": url, "author": "Dev Two",
            "body": body, "format": format})
        };
        let comments = [listed("html", "<p>Old</p>"), listed("markdown", "Say `\"`")];
        assert_eq!(read["comments"], json!({"read": comments}));
        let link = "https://dev.azure.com/acme/00000000-0000-0000-0000-000000000001/_git/\
                    00000000-0000-0000-0000-000000000002/pullrequest/1";
        let shown = |id: i64, resolved: bool| {
            json!({"id": id.to_string(),
            "url": format!("{link}?discussionId={id}"), "file": null, "line": null,
            "comments": [{"author": "Dev Two", "body": "Why?"}], "resolved": resolved, "unread": 0})
        };
        let shown: Vec<Value> = (3..9).map(|id| shown(id, id > 4)).collect();
        let pull_request = json!({"url": link, "read": shown});
        assert_eq!(read["pullRequests"], json!([pull_request]));

        // The first page alone would hide that there are more.
        let mut refused = pages[1].clone();
        refused["exit"] = 1.into();
        show(&mut scenario, &[refused]);
        farm.host.script(&scenario);
        let (_, read) = threads_tab(&farm.host, 1).await;
        assert!(read["comments"]["error"].is_string(), "{read}");
        assert_eq!(read["pullRequests"], json!([pull_request]));
    }
}

async fn related(host: &Host, number: u64) -> (u16, Value) {
    let path = format!("/api/projects/1/work-items/{number}/related");
    send(reqwest::Method::GET, host, &path, &json!({})).await
}

fn listed_item(number: i64, url: &str, kind: Value, state: &str, closed: bool) -> Value {
    json!({"number": number, "url": url, "title": format!("Title {number}"), "kind": kind,
        "state": state, "closed": closed})
}

#[tokio::test]
async fn the_overview_gets_every_related_issue_from_github_with_tracker_writes_off() {
    let ours = "https://github.com/kurokeita/agents_farm/issues";
    let theirs = "https://github.com/acme/widgets/issues";
    let issue = |number: i64, at: &str, state: &str, kind: Value| {
        json!({"number": number, "title": format!("Title {number}"),
        "url": format!("{at}/{number}"), "state": state, "issueType": kind})
    };
    let list = |total: usize, nodes: Value| json!({"totalCount": total, "nodes": nodes});
    let answer = |facts: Value| {
        json!({
            "args": ["api", "graphql", "-F", format!("number={TRIAGED}"), "-f", "owner=kurokeita",
                     "-f", "name=agents_farm", "-f", "operationName=RelatedIssues",
                     "-f", format!("query={ISSUES_QUERY}")],
            "stdout": json!({"data": {"viewer": {"login": "kurokeita"},
                "repository": {"issue": facts}}}).to_string(),
        })
    };
    let every = answer(json!({
        "parent": issue(35, ours, "OPEN", json!({"name": "Feature"})),
        // The schema allows a null for one that the dev may not read.
        "subIssues": list(250, json!([issue(42, ours, "CLOSED", Value::Null), null])),
        "blockedBy": list(1, json!([issue(7, theirs, "OPEN", Value::Null)])),
        "blocking": list(1, json!([issue(43, ours, "OPEN", Value::Null)])),
        "duplicateOf": issue(44, ours, "OPEN", Value::Null),
    }));
    let none = answer(json!({"parent": null, "subIssues": list(0, json!([])),
        "blockedBy": list(0, json!([])), "blocking": list(0, json!([])), "duplicateOf": null}));
    let mut failing = every.clone();
    failing["stderr"] = "gh: HTTP 502".into();
    failing["exit"] = 1.into();
    let with = |answer: Value| {
        let mut scenario = triage_scenario(facts(&[], &[]), &[], json!({}));
        scenario["gh"].as_array_mut().unwrap().push(answer);
        scenario
    };
    let farm = TriageFarm::start(&with(every)).await;
    std::fs::write(farm.fake_file(".env"), "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();

    let (status, read) = related(&farm.host, TRIAGED).await;

    assert_eq!(status, 200, "{read}");
    let one = |kind: &str, unread: i64, number: i64, at: &str, type_name: Value, state: &str| {
        let url = format!("{at}/{number}");
        let item = listed_item(number, &url, type_name, state, state == "closed");
        json!({"kind": kind, "items": [item], "unread": unread})
    };
    let expected = [
        one("Parent", 0, 35, ours, "Feature".into(), "open"),
        one("Sub-issues", 249, 42, ours, Value::Null, "closed"),
        one("Blocked by", 0, 7, theirs, Value::Null, "open"),
        one("Blocking", 0, 43, ours, Value::Null, "open"),
        one("Duplicate of", 0, 44, ours, Value::Null, "open"),
    ];
    assert_eq!(read, json!(expected));

    farm.host.script(&with(none));
    assert_eq!(related(&farm.host, TRIAGED).await, (200, json!([])));

    farm.host.script(&with(failing));
    let (status, read) = related(&farm.host, TRIAGED).await;
    assert_eq!(status, 502, "{read}");
    let error = read["error"].as_str().unwrap();
    assert!(error.contains("HTTP 502"), "{error}");

    assert_eq!(related(&farm.host, 9999).await.0, 404);
    assert_eq!(farm.host.calls("gh"), [Value::Null; 0]);
}

/// The one call for the titles of `ids`, which can be in any project of the organization.
fn azure_titles(ids: &[i64], items: &[Value]) -> Value {
    let args = [
        "devops",
        "invoke",
        "--area",
        "wit",
        "--resource",
        "workItemsBatch",
        "--api-version",
        "7.1",
    ];
    let fields = [
        "System.TeamProject",
        "System.WorkItemType",
        "System.Title",
        "System.State",
        "Microsoft.VSTS.Common.ClosedDate",
    ];
    let body = json!({"ids": ids, "fields": fields, "errorPolicy": "omit"});
    az_call(&args, body, &json!({ "value": items }))
}

const AZURE_PROJECT_ID: &str = "00000000-0000-0000-0000-000000000001";

/// Work item 1 with a pull request and `relations`: the type of each link, its name, the organization
/// that it leads to and the id there.
fn azure_related(relations: &[(&str, &str, &str, i64)]) -> Value {
    let mut recorded = with_pull_request(azure_seed("New", "", ""), 1);
    let links = relations.iter().map(|(rel, name, organization, id)| {
        let url = format!(
            "https://dev.azure.com/{organization}/{AZURE_PROJECT_ID}/_apis/wit/workItems/{id}"
        );
        json!({"rel": rel, "url": url, "attributes": {"isLocked": false, "name": name}})
    });
    let all = recorded["items"]["value"][0]["relations"].as_array_mut();
    all.unwrap().extend(links);
    recorded
}

#[tokio::test]
async fn the_overview_gets_every_related_work_item_from_azure_devops_with_tracker_writes_off() {
    let link = |rel: &'static str, name: &'static str, id: i64| (rel, name, "acme", id);
    let mut recorded = azure_related(&[
        link("Microsoft.VSTS.Common.TestedBy-Forward", "Tested By", 21),
        link("System.LinkTypes.Duplicate-Reverse", "Duplicate Of", 20),
        link("System.LinkTypes.Duplicate-Forward", "Duplicate", 19),
        link("System.LinkTypes.Dependency-Forward", "Successor", 18),
        link("System.LinkTypes.Dependency-Reverse", "Predecessor", 17),
        link("System.LinkTypes.Related", "Related", 16),
        link("System.LinkTypes.Hierarchy-Forward", "Child", 15),
        link("System.LinkTypes.Hierarchy-Forward", "Child", 14),
        link("System.LinkTypes.Hierarchy-Reverse", "Parent", 2),
        // The 2 of another organization is another work item.
        (
            "System.LinkTypes.Remote.Related",
            "Remote Related",
            "other",
            2,
        ),
    ]);
    let links = recorded["items"]["value"][0]["relations"].as_array_mut();
    links.unwrap().extend([
        json!({"rel": "Hyperlink", "url": "https://dev.azure.com/acme/_apis/wit/workItems/99"}),
        json!({"rel": "AttachedFile", "url": "https://dev.azure.com/acme/_apis/wit/attachments/9",
            "attributes": {"name": "log.txt"}}),
    ]);
    let title = |id: i64, project: &str, kind: &str, state: &str, closed: Option<&str>| {
        let mut fields = json!({"System.TeamProject": project, "System.WorkItemType": kind,
            "System.Title": format!("Title {id}"), "System.State": state});
        if let Some(closed) = closed {
            fields["Microsoft.VSTS.Common.ClosedDate"] = closed.into();
        }
        json!({"id": id, "rev": 1, "fields": fields})
    };
    let day = Some("2026-12-23T07:44:51.413Z");
    let titles = azure_titles(
        &[2, 14, 15, 16, 17, 18, 19, 20, 21],
        &[
            title(2, "agents-farm", "Product Backlog Item", "Committed", None),
            title(14, "agents-farm", "Task", "Done", day),
            title(15, "agents-farm", "Task", "Removed", None),
            title(16, "My Barn", "User Story", "Closed", day),
            title(17, "My Barn", "User Story", "Active", None),
            title(18, "agents-farm", "Bug", "New", None),
            title(19, "agents-farm", "Bug", "New", None),
            title(20, "agents-farm", "Bug", "New", None),
            // 21 is deleted, or the dev may not read it.
            Value::Null,
        ],
    );
    let with = |answer: &Value| {
        let mut scenario = azure_scenario(&recorded, &[IN_SPRINT]);
        let calls = scenario["az"].as_array_mut().unwrap();
        calls.push(answer.clone());
        scenario
    };
    let farm = AzureFarm::start(with(&titles), 100).await;
    poll_until(&farm.host, |p| p["status"] == "ok").await;
    let env_file = farm.host.fakes.path().join(".env");
    std::fs::write(env_file, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();

    let (status, read) = related(&farm.host, 1).await;

    assert_eq!(status, 200, "{read}");
    let here = |id: i64, kind: &str, state: &str, closed: bool| {
        let url = format!("{AZURE_URL}/_workitems/edit/{id}");
        listed_item(id, &url, kind.into(), state, closed)
    };
    let barn = |id: i64, state: &str, closed: bool| {
        let url = format!("https://dev.azure.com/acme/My%20Barn/_workitems/edit/{id}");
        listed_item(id, &url, "User Story".into(), state, closed)
    };
    let untitled = |organization: &str, id: i64| {
        let project = format!("https://dev.azure.com/{organization}/{AZURE_PROJECT_ID}");
        json!({"number": id, "url": format!("{project}/_workitems/edit/{id}"), "title": null,
            "kind": null, "state": null, "closed": false})
    };
    let parent = here(2, "Product Backlog Item", "Committed", false);
    let children = json!([
        here(15, "Task", "Removed", true),
        here(14, "Task", "Done", true)
    ]);
    let expected = [
        ("Parent", json!([parent])),
        ("Child", children),
        ("Related", json!([barn(16, "Closed", true)])),
        ("Predecessor", json!([barn(17, "Active", false)])),
        ("Successor", json!([here(18, "Bug", "New", false)])),
        ("Duplicate", json!([here(19, "Bug", "New", false)])),
        ("Duplicate Of", json!([here(20, "Bug", "New", false)])),
        ("Remote Related", json!([untitled("other", 2)])),
        ("Tested By", json!([untitled("acme", 21)])),
    ]
    .map(|(kind, items)| json!({"kind": kind, "items": items, "unread": 0}));
    assert_eq!(read, json!(expected));

    let mut refused = titles;
    refused["exit"] = 1.into();
    refused["stderr"] = "TF400813: not authorized".into();
    farm.host.script(&with(&refused));
    let (status, read) = related(&farm.host, 1).await;
    assert_eq!(status, 502, "{read}");
    let error = read["error"].as_str().unwrap();
    assert!(error.contains("TF400813"), "{error}");
    assert_eq!(farm.host.calls("az"), [Value::Null; 0]);
}

#[tokio::test]
async fn an_azure_devops_work_item_lists_the_first_100_of_a_kind_and_none_without_a_relation() {
    let child = |id| ("System.LinkTypes.Hierarchy-Forward", "Child", "acme", id);
    let children: Vec<_> = (100..350).map(child).collect();
    let first: Vec<i64> = (100..200).collect();
    let mut scenario = azure_scenario(&azure_related(&children), &[IN_SPRINT]);
    let titles = azure_titles(&first, &[]);
    scenario["az"].as_array_mut().unwrap().push(titles);
    let farm = AzureFarm::start(scenario, 100).await;
    poll_until(&farm.host, |p| p["status"] == "ok").await;

    let (status, read) = related(&farm.host, 1).await;

    assert_eq!(status, 200, "{read}");
    assert_eq!(read.as_array().unwrap().len(), 1);
    assert_eq!(read[0]["items"].as_array().unwrap().len(), 100);
    assert_eq!(read[0]["unread"], 150);

    // It asks for no titles, since that call is not in the scenario.
    let alone = AzureFarm::start(azure_scenario(&azure_related(&[]), &[IN_SPRINT]), 100).await;
    poll_until(&alone.host, |p| p["status"] == "ok").await;
    assert_eq!(related(&alone.host, 1).await, (200, json!([])));
}

fn closed(reason: &str) -> Value {
    let mut facts = facts(&[], &["kurokeita"]);
    facts["state"] = "CLOSED".into();
    facts["stateReason"] = reason.into();
    facts
}

fn taken() -> Value {
    facts(&[], &["someone-else"])
}

impl TriageFarm {
    /// Run 1 made its claim and is at implement, whose agent never ends by itself.
    async fn at_implement(paused: bool) -> TriageFarm {
        let stages = working(json!({"implement": {"until": "/never"}}));
        let scenario = triage_scenario(facts(&[], &[]), &[CLAIM], stages);
        let farm = TriageFarm::start(&scenario).await;
        assert_eq!(farm.work().await.0, 200);
        farm.until_agent_spoke(2).await;
        if paused {
            assert_eq!(farm.command("pause", &json!({})).await.0, 200);
            farm.until_run_is("paused").await;
        }
        farm
    }

    /// The one Notice of a run that an outside edit stopped.
    async fn stopped_outside(&self, what: &str) -> Value {
        self.until_run_is("stopped").await;
        let notice = self.inbox_of(1).await.remove(0);
        assert_eq!(notice["reason"], "stopped outside", "{notice}");
        assert_eq!(notice["title"], "Run stopped");
        assert_eq!(notice["workItem"], TRIAGED);
        assert_eq!(notice["actions"], json!(["dismiss"]));
        assert!(notice["body"].as_str().unwrap().contains(what), "{notice}");
        assert_eq!(busy_farmhands(&self.host).await, json!([]));
        notice
    }
}

#[tokio::test]
async fn an_edit_in_the_tracker_stops_a_working_run_and_keeps_its_work() {
    for (edit, over, what) in [
        (closed("COMPLETED"), true, "It is done."),
        (closed("NOT_PLANNED"), true, "closed without being done"),
        (facts(&["wontfix"], &["kurokeita"]), true, "`wontfix`"),
        (taken(), false, "assigned to someone-else"),
        (
            facts(&["ready-for-human"], &["kurokeita"]),
            false,
            "`ready-for-human`",
        ),
    ] {
        for paused in [false, true] {
            let farm = TriageFarm::at_implement(paused).await;

            farm.show(edit.clone());

            if over {
                farm.until_run_is("stopped").await;
                let notice = farm.teardown_notice().await;
                let body = notice["body"].as_str().unwrap();
                assert!(body.contains("factory stopped its run"), "{body}");
                assert!(body.contains(what), "{body}");
                assert!(body.contains("not seen every pull request"), "{body}");
                assert_eq!(busy_farmhands(&farm.host).await, json!([]));
            } else {
                let notice = farm.stopped_outside(what).await;
                let dismiss = format!("/api/inbox/{}/dismiss", notice["id"]);
                let answer = send(reqwest::Method::POST, &farm.host, &dismiss, &json!({})).await;
                assert_eq!(answer.0, 200);
                farm.inbox_of(0).await;
            }
            assert!(farm.worktree().exists() && farm.has_branch(BRANCH));
            assert!(farm.run_file("agent-2.jsonl").exists());
            assert_eq!(farm.host.tracker_writes(), [CLAIM], "nothing is released");
            assert_eq!(farm.host.calls("claude").len(), 2);
        }
    }
}

#[tokio::test]
async fn an_edit_in_the_tracker_stops_a_triage_run_with_one_notice_and_takes_its_worktree() {
    for (edit, what) in [
        (closed("COMPLETED"), "It is done."),
        (closed("NOT_PLANNED"), "closed without being done"),
        (taken(), "assigned to someone-else"),
    ] {
        for paused in [false, true] {
            let live = json!({"until": "/never"});
            let seed = facts(&["needs-info"], &[]);
            let farm = TriageFarm::start(&triage_scenario(seed, &[CLAIM], live)).await;
            assert_eq!(farm.plant().await.0, 200);
            farm.until_agent_spoke(1).await;
            if paused {
                assert_eq!(farm.command("pause", &json!({})).await.0, 200);
                farm.until_run_is("paused").await;
            }

            farm.show(edit.clone());

            farm.stopped_outside(what).await;
            assert_eq!(farm.worktrees(), 0);
            assert_eq!(farm.host.tracker_writes(), [CLAIM]);
        }
    }
}

#[tokio::test]
async fn a_triage_run_goes_on_after_the_tag_that_its_own_agent_can_set() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    assert_eq!(farm.plant().await.0, 200);
    farm.until_agent_spoke(1).await;

    farm.polled(&facts(&["ready-for-human"], &["kurokeita"]))
        .await;

    farm.until_run_is("running").await;
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn an_outside_edit_closes_an_open_question() {
    let input = json!({"questions": [question("Which?", false)]});
    let farm = TriageFarm::asked(&[request("one", "AskUserQuestion", &input)]).await;
    let entry = farm.inbox_of(1).await.remove(0);
    assert_eq!(entry["kind"], "question", "{entry}");

    farm.show(taken());

    farm.stopped_outside("assigned to someone-else").await;
    assert_ne!(farm.answer(&entry, &["One"]).await, 200);
}

#[tokio::test]
async fn an_outside_edit_stops_a_run_that_waits_with_a_retry_stage() {
    let farm = TriageFarm::start(&claimed_with_items(json!({"result": null}), 100..101)).await;
    farm.plant().await;
    farm.until_paused().await;
    let live = json!({"until": "/never"});
    farm.host
        .script(&claimed_with_items(live.clone(), 100..101));
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(2).await;
    assert_eq!(farm.command("retry", &json!({})).await.0, 200);
    farm.until_run_is("waiting").await;

    farm.host
        .script(&beside(triage_scenario(taken(), &[], live), 100..101));

    farm.until_run_is("stopped").await;
    let notice = farm.inbox_of(1).await.remove(0);
    assert_eq!(notice["reason"], "stopped outside", "{notice}");
    until_at_work(&farm.host, &[100]).await;
    farm.stop_run(2).await;
    farm.until_agents_started(2).await;
}

/// The list leaves work item 41 out, and work item 40 in it has `title`.
fn unlisted(facts: Value, title: &str) -> Value {
    let mut scenario = triage_scenario(facts, &[], json!({}));
    let list = &mut scenario["gh"][0]["stdout"];
    let mut pages: Value = serde_json::from_str(list.as_str().unwrap()).unwrap();
    for page in pages.as_array_mut().unwrap() {
        let nodes = page["data"]["repository"]["issues"]["nodes"].as_array_mut();
        let nodes = nodes.unwrap();
        nodes.retain(|issue| issue["number"] != TRIAGED);
        for issue in nodes.iter_mut().filter(|issue| issue["number"] == 40) {
            issue["title"] = title.into();
        }
    }
    *list = pages.to_string().into();
    scenario
}

#[tokio::test]
async fn a_failed_poll_or_a_gap_in_the_list_stops_no_run() {
    for paused in [false, true] {
        let farm = TriageFarm::at_implement(paused).await;
        let state = if paused { "paused" } else { "running" };
        let mut failing = triage_scenario(closed("COMPLETED"), &[], json!({}));
        failing["gh"][0]["exit"] = 1.into();
        farm.host.script(&failing);
        poll_until(&farm.host, |p| p["status"] == "failed").await;
        farm.until_run_is(state).await;

        for title in ["one poll", "one more"] {
            farm.host
                .script(&unlisted(facts(&[], &["kurokeita"]), title));
            let shown = |p: &Value| {
                item(p, TRIAGED).is_none() && item(p, 40).is_some_and(|w| w["title"] == title)
            };
            poll_until(&farm.host, shown).await;
        }
        farm.until_run_is(state).await;
        farm.inbox_of(0).await;

        farm.host
            .script(&unlisted(closed("COMPLETED"), "read alone"));

        farm.until_run_is("stopped").await;
        let notice = farm.teardown_notice().await;
        assert!(notice["body"].as_str().unwrap().contains("It is done."));
    }
}

#[tokio::test]
async fn a_tag_from_before_the_run_stops_it_only_once_it_was_gone_and_came_back() {
    let for_human = facts(&["ready-for-human"], &["kurokeita"]);
    let stages = working(json!({"implement": {"until": "/never"}}));
    let farm = TriageFarm::start(&triage_scenario(for_human.clone(), &[], stages)).await;
    std::fs::write(farm.fake_file(".env"), "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;

    farm.polled(&for_human).await;
    farm.until_run_is("running").await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    // As in a file from before the column.
    let unknown = "UPDATE runs SET seen_not_for_human = NULL";
    farm.db().execute(unknown, []).unwrap();
    let farm = farm.restarted(triage_scenario(for_human.clone(), &[], json!({})));
    farm.polled(&for_human).await;
    farm.until_run_is("paused").await;
    farm.inbox_of(0).await;

    farm.polled(&facts(&[], &["kurokeita"])).await;
    farm.until_run_is("paused").await;
    farm.show(for_human);

    farm.stopped_outside("`ready-for-human`").await;
}

#[tokio::test]
async fn a_run_goes_on_after_the_writes_of_its_own_start_and_edits_that_do_not_matter() {
    let seed = facts(&["ready-for-human"], &[]);
    let writes = [CLAIM, "--remove-label ready-for-human"];
    let stages = working(json!({"implement": {"until": "/never"}}));
    let farm = TriageFarm::start(&triage_scenario(seed, &writes, stages)).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    let mut edited = facts(&["bug"], &["kurokeita"]);
    edited["body"] = "Another description.".into();
    let shared = facts(&[], &["someone-else", "kurokeita"]);

    for goes_on in [edited, shared, facts(&[], &[])] {
        farm.polled(&goes_on).await;
        farm.until_run_is("running").await;
    }

    farm.inbox_of(0).await;
    assert_eq!(farm.host.tracker_writes(), writes);
}

#[tokio::test]
async fn an_outside_edit_at_the_same_moment_as_a_pause_or_a_stop_ends_in_one_state() {
    for command in ["pause", "stop"] {
        let stages = working(json!({"implement": {"stuck": true}}));
        let scenario = triage_scenario(facts(&[], &[]), &[CLAIM, RELEASE], stages);
        let farm = TriageFarm::start(&scenario).await;
        assert_eq!(farm.work().await.0, 200);
        farm.until_agent_spoke(2).await;

        let nothing = json!({});
        let edit = async {
            wait_for(|| !farm.host.calls("interrupt").is_empty()).await;
            farm.show(taken());
        };
        let (answer, ()) = tokio::join!(farm.command(command, &nothing), edit);

        assert_eq!(answer.0, 200, "{answer:?}");
        farm.until_run_is("stopped").await;
        farm.polled(&taken()).await;
        // On a slow machine the dev's Stop is over before the poll that brings the edit.
        if farm.host.tracker_writes() == [CLAIM, RELEASE] {
            assert_eq!(command, "stop");
            farm.inbox_of(0).await;
        } else {
            assert_eq!(farm.host.tracker_writes(), [CLAIM]);
            farm.stopped_outside("assigned to someone-else").await;
        }
        assert!(farm.worktree().exists());
        assert_eq!(farm.host.calls("claude").len(), 2);
    }
}

#[tokio::test]
async fn the_first_good_poll_after_a_restart_stops_a_paused_run() {
    let farm = TriageFarm::at_implement(true).await;

    let farm = farm.restarted(json!({}));

    poll_until(&farm.host, |p| p["status"] == "failed").await;
    farm.until_run_is("paused").await;
    farm.show(taken());
    farm.until_run_is("stopped").await;
    let notices = farm.inbox_of(1).await;
    assert_eq!(notices[0]["reason"], "stopped outside", "{notices:?}");
    assert!(farm.host.tracker_writes().is_empty());
}

#[tokio::test]
async fn a_merge_during_a_run_stops_it_and_tears_its_clean_worktree_down() {
    let push = format!("git push -q -u origin {BRANCH}");
    let stages = json!({"implement": {"run": COMMIT}, "draft-pr": {"run": push},
        "summary": {"until": "/never"}});
    let farm = TriageFarm::held(stages).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(5).await;

    farm.squash_merge(json!({}));

    farm.until_run_is("stopped").await;
    wait_for(|| !farm.worktree().exists()).await;
    wait_for(|| !farm.has_branch(BRANCH)).await;
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn a_teardown_notice_from_before_the_run_does_not_hide_why_the_run_was_stopped() {
    let farm = TriageFarm::stopped().await;
    farm.show(closed("COMPLETED"));
    let old = farm.teardown_notice().await;
    assert!(!old["body"].as_str().unwrap().contains("stopped its run"));
    farm.host.script(&TriageFarm::held_scenario(
        json!({"verify": {"until": "/never"}}),
    ));
    farm.until("working", false).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_run_is_at("running", "verify").await;

    farm.show(closed("COMPLETED"));

    farm.until_run_is("stopped").await;
    let says_why = |s: &Value| {
        let inbox = s["inbox"].as_array().unwrap();
        inbox.len() == 1 && inbox[0]["body"].as_str().unwrap().contains("It is done.")
    };
    snapshot_until(&farm.host, says_why).await;
    farm.teardown_notice().await;
}

#[tokio::test]
async fn a_work_item_that_is_open_again_before_its_run_stopped_still_gets_the_notice() {
    let stages = working(json!({"implement": {"stuck": true}}));
    let scenario = triage_scenario(facts(&[], &["kurokeita"]), &[RELEASE], stages);
    let farm = TriageFarm::start(&scenario).await;
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    farm.show(closed("COMPLETED"));
    wait_for(|| !farm.host.calls("interrupt").is_empty()).await;

    farm.show(facts(&[], &["kurokeita"]));

    farm.until_run_is("stopped").await;
    let notice = farm.teardown_notice().await;
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("It is done."), "{body}");
    assert!(farm.worktree().exists());
}

#[tokio::test]
async fn an_edit_that_is_read_late_leaves_the_teardown_of_a_stopped_run_alone() {
    let stages = working(json!({"implement": {"until": "/never"}}));
    let scenario = triage_scenario(facts(&[], &["kurokeita"]), &[RELEASE], stages);
    let farm = TriageFarm::start(&scenario).await;
    let [read, go] = ["read", "go"].map(|f| farm.fake_file(f));
    let script = format!("until [ -e '{go}' ]; do sleep 0.1; done; rm -rf \"$PWD\"");
    assert_eq!(farm.save_settings(teardown_script(&script)).await.0, 200);
    assert_eq!(farm.work().await.0, 200);
    farm.until_agent_spoke(2).await;
    let mut slow = triage_scenario(closed("COMPLETED"), &[], working(json!({})));
    let calls = slow["gh"].as_array_mut().unwrap();
    let is_the_read = |call: &&mut Value| call["args"].to_string().contains("OneIssue\"");
    calls.iter_mut().find(is_the_read).unwrap()["until"] = read.clone().into();
    farm.host.script(&slow);
    wait_for(|| std::path::Path::new(&format!("{read}.asked")).exists()).await;

    farm.show(closed("COMPLETED"));
    farm.stop_run(1).await;
    assert_eq!(farm.tear_down().await.0, 200);
    std::fs::write(&read, "").unwrap();
    farm.polled(&closed("COMPLETED")).await;
    std::fs::write(&go, "").unwrap();

    wait_for(|| !farm.worktree().exists()).await;
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn a_paused_run_does_not_go_on_with_a_work_item_that_someone_else_took() {
    let farm = TriageFarm::at_implement(true).await;
    // No poll brings the new owner, only the dev's Refresh.
    let mut unlisted = triage_scenario(taken(), &[RELEASE], working(json!({})));
    unlisted["gh"][0]["exit"] = 1.into();
    farm.host.script(&unlisted);
    poll_until(&farm.host, |p| p["status"] == "failed").await;
    let refresh = format!("/api/projects/1/work-items/{TRIAGED}/refresh");
    let answer = send(reqwest::Method::POST, &farm.host, &refresh, &json!({})).await;
    assert_eq!(answer.0, 200, "{answer:?}");

    let refused = farm.command("retry", &json!({})).await;

    let why = json!({"error": "#41 is assigned to someone-else"});
    assert_eq!(refused, (409, why));
    farm.until_run_is("paused").await;
    assert_eq!(farm.host.calls("claude").len(), 2);
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
}

#[tokio::test]
async fn a_work_item_that_someone_else_took_keeps_a_read_only_plot_until_its_worktree_goes() {
    let farm = TriageFarm::at_implement(false).await;
    farm.show(taken());
    farm.stopped_outside("assigned to someone-else").await;
    // Its state is that of a seed now, and no seed of another person has a plot.
    let seed = facts(&["needs-info"], &["someone-else"]);
    farm.polled(&seed).await;
    let poll = farm.until("needs-info", false).await;
    assert!(stands_on_a_plot(&poll), "{poll}");
    assert!(poll["worktrees"]["41"].is_object(), "{poll}");
    assert_eq!(transcript(&farm.host).await.0, 200);

    let refused = [
        farm.work().await,
        farm.plant().await,
        farm.move_to("send-back").await,
        farm.command("setup", &json!({})).await,
        farm.delete_transcripts().await,
    ];
    for (status, body) in refused {
        assert_eq!(status, 409, "{body}");
    }
    assert!(farm.run_file("agent-2.jsonl").exists());

    assert_eq!(farm.tear_down().await.0, 200);

    let gone = |poll: &Value| item(poll, TRIAGED).is_some() && !stands_on_a_plot(poll);
    poll_until(&farm.host, gone).await;
    assert!(!farm.worktree().exists());
}

#[tokio::test]
async fn an_edit_on_azure_devops_stops_a_run_and_writes_nothing() {
    let mut deleted = azure_seed("Committed", "", "");
    deleted["items"]["value"] = json!([]);
    for (edit, reason, what) in [
        (
            azure_seed("Done", "", "me"),
            "teardown due",
            Some("It is done."),
        ),
        (
            azure_seed("Removed", "", "me"),
            "teardown due",
            Some("closed without being done"),
        ),
        (
            azure_seed("Committed", "wontfix", "me"),
            "teardown due",
            Some("`wontfix`"),
        ),
        (deleted, "teardown due", Some("gone from the tracker")),
        (
            azure_seed("Committed", "", "octocat"),
            "stopped outside",
            Some("assigned to octocat"),
        ),
        (
            azure_seed("Committed", "ready-for-human", "me"),
            "stopped outside",
            Some("`ready-for-human`"),
        ),
        (azure_seed("Committed", "irrigation", ""), "", None),
    ] {
        for paused in [false, true] {
            let live = json!({"until": "/never"});
            let held = azure_seed("Committed", "", "me");
            let runs = AzureRuns::start(azure_run_scenario(&held, &[], &live)).await;
            let host = &runs.farm.host;
            assert_eq!(runs.command("work", &run_settings()).await.0, 200);
            wait_for(|| !host.calls("stdin").is_empty()).await;
            if paused {
                let pause = "/api/runs/1/pause";
                let answer = send(reqwest::Method::POST, host, pause, &json!({})).await;
                assert_eq!(answer.0, 200);
                runs.until_run_is("paused").await;
            }

            host.script(&azure_run_scenario(&edit, &[], &live));

            if let Some(what) = what {
                runs.until_run_is("stopped").await;
                let has_notice = |s: &Value| s["inbox"].as_array().unwrap().len() == 1;
                let notice = snapshot_until(host, has_notice).await["inbox"][0].clone();
                assert_eq!(notice["reason"], reason, "{notice}");
                assert!(notice["body"].as_str().unwrap().contains(what), "{notice}");
            } else {
                for title in ["one poll", "one more"] {
                    let mut edit = edit.clone();
                    edit["items"]["value"][0]["fields"]["System.Title"] = title.into();
                    host.script(&azure_run_scenario(&edit, &[], &live));
                    let shown = |p: &Value| item(p, 1).is_some_and(|w| w["title"] == title);
                    poll_until(host, shown).await;
                }
                runs.until_run_is(if paused { "paused" } else { "running" })
                    .await;
            }
            assert_eq!(runs.worktrees(), 1);
            assert!(runs.writes().is_empty(), "{:?}", runs.writes());
        }
    }
}

const IGNORE_RULE: &str = ".claude/worktrees/";
const OUR_URL: &str = "https://github.com/kurokeita/agents_farm";
const OUR_ITEM: (u64, &str) = (TRIAGED, "kurokeita-agents-farm");

/// Where the factory on `data` cuts the `kind` worktree of its project 1 in `clone`. `item` is the
/// number and the tracker part of the name.
fn worktree_in(clone: &Path, data: &Path, kind: &str, item: (u64, &str)) -> std::path::PathBuf {
    let db = rusqlite::Connection::open(data.join("agents_farm.sqlite")).unwrap();
    let stored = "SELECT value ->> '$' FROM settings WHERE key = 'host.factory_id'";
    let id: String = db.query_row(stored, [], |r| r.get(0)).unwrap();
    let (number, tracker) = item;
    let name = format!("{number}-{kind}-{id}-1-{tracker}");
    let clone = clone.canonicalize().unwrap();
    clone.join(".claude/worktrees").join(name)
}

fn ignore_rules(clone: &Path) -> usize {
    let file = git(clone, &["rev-parse", "--git-path", "info/exclude"]);
    let text = std::fs::read_to_string(clone.join(file)).unwrap_or_default();
    text.lines().filter(|line| *line == IGNORE_RULE).count()
}

/// The only one is the `kind` one of `item`, and nothing else in the clone tells of it.
fn assert_its_worktree_is_in_the_clone(clone: &Path, data: &Path, kind: &str, item: (u64, &str)) {
    let list = git(clone, &["worktree", "list", "--porcelain"]);
    let folders = list.lines().filter_map(|l| l.strip_prefix("worktree "));
    let folders: Vec<&Path> = folders.skip(1).map(Path::new).collect();
    let [folder] = folders[..] else {
        panic!("{list}")
    };
    let place = clone.canonicalize().unwrap().join(".claude/worktrees");
    assert_eq!(folder.parent(), Some(&*place));
    let expected = worktree_in(clone, data, kind, item);
    assert_eq!(folder.file_name(), expected.file_name());
    assert_eq!(git(clone, &["status", "--porcelain"]), "");
    assert_eq!(ignore_rules(clone), 1);
    assert!(data.join("runs").is_dir());
    assert!(!data.join("worktrees").exists());
}

#[tokio::test]
async fn every_run_gets_its_worktree_in_the_clone_where_git_ignores_it() {
    let live = json!({"until": "/never"});
    let stages = json!({"verify": live});
    for (command, kind, farm) in [
        ("triage", "triage", TriageFarm::claimed(live.clone()).await),
        ("work", "work", TriageFarm::held(stages).await),
    ] {
        for run in [1, 2] {
            let (status, body) = farm.start_run(command, &run_settings()).await;
            assert_eq!(status, 200, "{body}");
            let (clone, data) = (farm.clone.path(), farm.data.path());
            assert_its_worktree_is_in_the_clone(clone, data, kind, OUR_ITEM);
            farm.stop_run(run).await;
        }
    }

    for (command, seed) in [
        ("triage", azure_seed("New", "needs-info", "me")),
        ("work", azure_seed("Committed", "", "me")),
    ] {
        let runs = AzureRuns::start(azure_run_scenario(&seed, &[], &live)).await;
        let (status, body) = runs.command(command, &run_settings()).await;
        assert_eq!(status, 200, "{body}");
        let (clone, data) = (runs.farm.clone.path(), runs.farm.data.path());
        assert_its_worktree_is_in_the_clone(clone, data, command, (1, "acme-agents-farm"));
    }
}

/// The name is `^[a-z0-9]+(-[a-z0-9]+)*$`.
fn assert_its_worktree_fits_a_host_name(clone: &Path, data: &Path, kind: &str, item: (u64, &str)) {
    assert_its_worktree_is_in_the_clone(clone, data, kind, item);
    let folder = worktree_in(clone, data, kind, item);
    let name = folder.file_name().unwrap().to_str().unwrap();
    let is_plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();
    let mut words = name.split('-');
    assert!(
        words.all(|w| !w.is_empty() && w.chars().all(is_plain)),
        "{name}"
    );
}

#[tokio::test]
async fn a_worktree_name_has_only_lowercase_letters_digits_and_single_hyphens() {
    let live = json!({"until": "/never"});
    let stages = json!({"verify": live});
    let claimed = triage_scenario(facts(&["needs-info"], &["kurokeita"]), &[], live.clone());
    for (command, mut scenario) in [
        ("triage", claimed),
        ("work", TriageFarm::held_scenario(stages)),
    ] {
        let farm = TriageFarm::start(&scenario).await;
        scenario["gh"] = gh_calls_for_repo(&scenario, "Acme", "My__Shop.Api_");
        farm.host.script(&scenario);
        let (clone, data) = (farm.clone.path(), farm.data.path());
        let url = "https://github.com/Acme/My__Shop.Api_";
        git(clone, &["remote", "set-url", "origin", url]);
        let (status, body) = edit_project(&farm.host, 1, clone, url).await;
        assert_eq!(status, 200, "{body}");
        let remote = farm.remote.path().to_str().unwrap();
        git(clone, &["remote", "set-url", "origin", remote]);
        poll_until(&farm.host, |p| p["status"] == "ok").await;

        let (status, body) = farm.start_run(command, &run_settings()).await;

        assert_eq!(status, 200, "{body}");
        let item = (TRIAGED, "acme-my-shop-api");
        assert_its_worktree_fits_a_host_name(clone, data, command, item);
    }

    for (command, seed) in [
        ("triage", azure_seed("New", "needs-info", "me")),
        ("work", azure_seed("Committed", "", "me")),
    ] {
        let scenario = azure_run_scenario(&seed, &[], &live);
        let runs = AzureRuns::start(scenario.clone()).await;
        let renamed = scenario
            .to_string()
            .replace("dev.azure.com/acme", "dev.azure.com/Acme")
            .replace("agents-farm", "My_Shop.Api  Web");
        let farm = &runs.farm;
        farm.host.script(&serde_json::from_str(&renamed).unwrap());
        let (clone, data) = (farm.clone.path(), farm.data.path());
        let url = "https://dev.azure.com/Acme/My_Shop.Api%20%20Web";
        let origin = format!("{url}/_git/My_Shop.Api%20%20Web");
        git(clone, &["remote", "set-url", "origin", &origin]);
        let edit = json!({"trackerUrl": url, "areaPath": "My_Shop.Api  Web\\Greenhouse"});
        let (status, body) = farm.save(reqwest::Method::PUT, "/1", edit).await;
        assert_eq!(status, 200, "{body}");
        let remote = runs.remote.path().to_str().unwrap();
        git(clone, &["remote", "set-url", "origin", remote]);
        poll_until(&farm.host, |p| p["status"] == "ok").await;

        let (status, body) = runs.command(command, &run_settings()).await;

        assert_eq!(status, 200, "{body}");
        let item = (1, "acme-my-shop-api-web");
        assert_its_worktree_fits_a_host_name(clone, data, command, item);
    }
}

#[tokio::test]
async fn the_ignore_rule_goes_after_what_the_exclude_file_has_and_only_when_it_lacks_one() {
    for (before, after) in [
        ("*.log", "*.log\n.claude/worktrees/\n"),
        ("/.claude/\n*.log", "/.claude/\n*.log"),
        (".claude/worktrees", ".claude/worktrees"),
    ] {
        let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
        let exclude = farm.clone.path().join(".git/info/exclude");
        std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
        std::fs::write(&exclude, before).unwrap();

        assert_eq!(farm.plant().await.0, 200);

        assert_eq!(std::fs::read_to_string(&exclude).unwrap(), after);
    }
}

#[tokio::test]
async fn a_linked_or_bare_clone_holds_worktrees_and_a_plain_folder_there_is_still_none() {
    for bare in [false, true] {
        let farm = TriageFarm::held(json!({"verify": {"until": "/never"}})).await;
        let folder = tempfile::tempdir().unwrap();
        let clone = folder.path().join("clone");
        let path = clone.to_str().unwrap();
        let make = if bare {
            ["clone", "-q", "--bare", ".", path]
        } else {
            ["worktree", "add", "-q", "--detach", path]
        };
        git(farm.clone.path(), &make);
        git(&clone, &["remote", "set-url", "origin", OUR_URL]);
        let (status, body) = edit_project(&farm.host, 1, &clone, OUR_URL).await;
        assert_eq!(status, 200, "{body}");
        let remote = farm.remote.path().to_str().unwrap();
        git(&clone, &["remote", "set-url", "origin", remote]);

        let (status, body) = farm.work().await;

        assert_eq!(status, 200, "{body}");
        let worktree = worktree_in(&clone, farm.data.path(), "work", OUR_ITEM);
        assert!(worktree.join(SETUP_SCRIPT).exists());
        assert_eq!(ignore_rules(&clone), 1);
        if !bare {
            assert_eq!(git(&clone, &["status", "--porcelain"]), "");
        }

        farm.stop_run(1).await;
        std::fs::remove_dir_all(&worktree).unwrap();
        std::fs::create_dir(&worktree).unwrap();
        let (status, body) = farm.work().await;
        assert_eq!(status, 409, "{body}");
    }
}

#[tokio::test]
async fn a_factory_leaves_each_folder_alone_that_it_did_not_make() {
    let farm = TriageFarm::stopped().await;
    let clone = farm.clone.path();
    let theirs = farm.worktree();
    let of_the_dev = clone.join(".claude/worktrees/my-feature");
    let add = ["worktree", "add", "-q", "-b", "my-feature"];
    git(clone, &[&add[..], &[of_the_dev.to_str().unwrap()]].concat());
    let data = tempfile::tempdir().unwrap();
    let other = Host::start_with(data.path(), TriageFarm::held_scenario(json!({})));
    let mut project = project_body(clone, OUR_URL);
    // Git would refuse the branch that the first factory has checked out.
    project["branchNameTemplate"] = "other/{id}".into();
    git(clone, &["remote", "set-url", "origin", OUR_URL]);
    let (status, body) = send(reqwest::Method::POST, &other, "/api/projects", &project).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["project"]["id"], 1, "the same id as in the first one");
    let remote = farm.remote.path().to_str().unwrap();
    git(clone, &["remote", "set-url", "origin", remote]);
    let has_nothing = |p: &Value| p["worktrees"] == json!({}) && p["removalBlockers"] == json!([]);
    let poll = poll_until(&other, |p| p["status"] == "ok").await;
    assert!(has_nothing(&poll), "{poll}");

    let of_the_item = format!("/api/projects/1/work-items/{TRIAGED}");
    let work = format!("{of_the_item}/work");
    let (status, body) = send(reqwest::Method::POST, &other, &work, &run_settings()).await;
    assert_eq!(status, 200, "{body}");
    let own = worktree_in(clone, data.path(), "work", OUR_ITEM);
    let is_over = |p: &Value| p["runs"][TRIAGED.to_string()][0]["state"] == "finished";
    let poll = poll_until(&other, is_over).await;
    let reason = farm.worktree_reason(TRIAGED, &own);
    assert_eq!(poll["removalBlockers"], json!([reason]));
    let reason = farm.worktree_reason(TRIAGED, &theirs);
    farm.removal_is_blocked_by(&[&reason]).await;

    let tear_down = format!("{of_the_item}/teardown");
    let (status, body) = send(reqwest::Method::POST, &other, &tear_down, &json!({})).await;
    assert_eq!(status, 200, "{body}");
    poll_until(&other, has_nothing).await;
    assert!(!own.exists());
    assert_eq!(farm.head(), format!("half done HEAD -> {BRANCH}"));
    assert_eq!(git(&of_the_dev, &["rev-parse", "--show-prefix"]), "");
    assert_eq!(ignore_rules(clone), 1);
}

#[tokio::test]
async fn a_changed_clone_path_is_refused_while_the_project_has_a_worktree() {
    let farm = TriageFarm::stopped().await;
    let worktree = farm.worktree();
    let farm = farm.restarted(TriageFarm::held_scenario(json!({})));
    let other = clone_with_origin(Some(OUR_URL));
    let before = projects(&farm.host).await;

    let (status, body) = edit_project(&farm.host, 1, other.path(), OUR_URL).await;

    assert_eq!(status, 409, "{body}");
    let reason = farm.worktree_reason(TRIAGED, &worktree);
    assert!(body["error"].as_str().unwrap().contains(&reason), "{body}");
    assert_eq!(projects(&farm.host).await, before);
    let same = json!({"clonePath": format!("{}/", farm.clone.path().display())});
    let (status, body) = farm.save_settings(same).await;
    assert_eq!(status, 200, "the same folder: {body}");

    std::fs::remove_dir_all(worktree).unwrap();
    let (status, body) = edit_project(&farm.host, 1, other.path(), OUR_URL).await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn a_worktree_that_moved_with_its_clone_is_torn_down_there() {
    let mut farm = TriageFarm::drafted(json!({})).await;
    let moved = tempfile::tempdir().unwrap();
    std::fs::rename(farm.clone.path(), moved.path()).unwrap();
    farm.clone = moved;
    let worktree = farm.worktree();
    let repair = ["worktree", "repair", worktree.to_str().unwrap()];
    git(farm.clone.path(), &repair);
    let (status, body) = farm.save_settings(json!({})).await;
    assert_eq!(status, 200, "{body}");

    let (status, body) = farm.tear_down().await;

    assert_eq!(status, 200, "{body}");
    wait_for(|| !worktree.exists()).await;
    wait_for(|| !farm.has_branch(BRANCH)).await;
    farm.inbox_of(0).await;
}

#[tokio::test]
async fn a_changed_clone_path_is_refused_while_a_run_is_about_to_cut_its_worktree() {
    let farm = TriageFarm::claimed(json!({"until": "/never"})).await;
    let [begun, go] = ["begun", "go"].map(|name| farm.fake_file(name));
    let held =
        format!("touch '{begun}'; while ! test -f '{go}'; do sleep 0.02; done; git-upload-pack");
    let set = ["config", "remote.origin.uploadpack", &held];
    git(farm.clone.path(), &set);
    let other = clone_with_origin(Some(OUR_URL));
    let change = async {
        wait_for(|| Path::new(&begun).exists()).await;
        let answer = edit_project(&farm.host, 1, other.path(), OUR_URL).await;
        std::fs::write(&go, "").unwrap();
        answer
    };

    let (planted, (status, body)) = tokio::join!(farm.plant(), change);

    assert_eq!(planted.0, 200, "{}", planted.1);
    assert_eq!(status, 409, "{body}");
    let reason = format!("a run on #{TRIAGED} is starting");
    assert!(body["error"].as_str().unwrap().contains(&reason), "{body}");
}

/// Two projects of two repositories on one tracker: Widgets, which is the farm's, and Web. They poll
/// only when they are saved, so all that a test sees after that comes from the factory itself.
struct OneBoard {
    farm: TriageFarm,
    web: tempfile::TempDir,
}

impl TriageFarm {
    async fn add_web(&self) -> tempfile::TempDir {
        self.add_web_on(OUR_URL).await
    }

    async fn add_web_on(&self, tracker_url: &str) -> tempfile::TempDir {
        let web = clone_with_origin(Some("https://github.com/acme/web.git"));
        git(
            web.path(),
            &["commit", "-q", "--allow-empty", "-m", "first"],
        );
        let mut body = project_body(web.path(), tracker_url);
        body["name"] = "Web".into();
        let (status, body) = send(reqwest::Method::POST, &self.host, "/api/projects", &body).await;
        assert_eq!(status, 200, "{body}");
        let local = self.remote.path().to_str().unwrap();
        git(web.path(), &["remote", "set-url", "origin", local]);
        web
    }
}

impl OneBoard {
    async fn start(scenario: &Value) -> OneBoard {
        let farm = TriageFarm::start_polling(scenario, 600_000).await;
        let web = farm.add_web().await;
        let board = OneBoard { farm, web };
        board.until(2, |poll| poll["status"] == "ok").await;
        board
    }

    async fn until(&self, project: u64, done: impl Fn(&Value) -> bool) -> Value {
        let id = project.to_string();
        let last = std::cell::RefCell::new(Value::Null);
        let seen = |snapshot: &Value| {
            last.replace(snapshot["farm"]["polls"][&id].clone());
            done(&last.borrow())
        };
        let waiting = snapshot_until(&self.farm.host, seen);
        let found = tokio::time::timeout(Duration::from_secs(10), waiting).await;
        let poll = last.into_inner();
        let state = item(&poll, TRIAGED).map(|w| &w["state"]);
        let plots = &poll["plots"];
        assert!(
            found.is_ok(),
            "project {project} stays with the item {state:?} and the plots {plots}"
        );
        poll
    }

    async fn command(&self, project: u64, command: &str, body: &Value) -> (u16, Value) {
        let path = format!("/api/projects/{project}/work-items/{TRIAGED}/{command}");
        send(reqwest::Method::POST, &self.farm.host, &path, body).await
    }

    async fn start_run(&self, project: u64, command: &str) {
        let (status, body) = self.command(project, command, &run_settings()).await;
        assert_eq!(status, 200, "{body}");
    }

    async fn is_kept_from(&self, project: u64, holder: &str) {
        let poll = self.until(project, |p| item(p, TRIAGED).is_none()).await;
        assert_eq!(poll["plots"], json!([null]));
        let settings = run_settings();
        let fix = json!({"settings": settings, "rows": [], "instructions": "Fix it."});
        for (command, body) in [("triage", &settings), ("work", &settings), ("rework", &fix)] {
            let (status, body) = self.command(project, command, body).await;
            assert_eq!(status, 409, "{command}: {body}");
            let error = body["error"].as_str().unwrap();
            assert!(error.contains(&format!("project {holder} ")), "{error}");
        }
        let threads = format!(
            "{}/api/projects/{project}/work-items/{TRIAGED}/threads",
            self.farm.host.base
        );
        assert_eq!(reqwest::get(threads).await.unwrap().status(), 404);
        let poll = self.until(project, |_| true).await;
        assert_eq!(poll["runs"], json!({}));
    }
}

#[tokio::test]
async fn a_held_work_item_is_in_no_other_project_until_its_run_and_its_worktree_are_gone() {
    let (unassigned, held) = (facts(&[], &[]), facts(&[], &["kurokeita"]));
    for (seed, tracker_writes, written) in [
        (&unassigned, "on", &[CLAIM, RELEASE][..]),
        (&unassigned, "off", &[]),
        (&held, "on", &[]),
    ] {
        let scenario = |facts: &Value| {
            let claude = working(json!({"verify": {"until": "/never"}}));
            triage_scenario(facts.clone(), &[CLAIM, RELEASE], claude)
        };
        let board = OneBoard::start(&scenario(seed)).await;
        let farm = &board.farm;
        let switch = format!("AGENTS_FARM_TRACKER_WRITES={tracker_writes}\n");
        std::fs::write(farm.fake_file(".env"), switch).unwrap();
        let place = |poll: &Value| (item(poll, TRIAGED).cloned(), poll["plots"].clone());
        let free = place(&board.until(2, |_| true).await);
        assert!(free.0.is_some());

        board.start_run(1, "work").await;
        board.is_kept_from(2, "Widgets").await;
        let (status, body) = board
            .command(2, "move", &json!({"action": "send-back"}))
            .await;
        assert_eq!(status, 409, "{body}");
        let why = match tracker_writes {
            "on" => "project Widgets ",
            _ => "Tracker writes are off",
        };
        assert!(body["error"].as_str().unwrap().contains(why), "{body}");

        // The other project polls while the tracker has what the run start wrote.
        farm.host.script(&scenario(&held));
        let (path, body) = ("/api/projects/2/poll", json!({}));
        let polled = send(reqwest::Method::POST, &farm.host, path, &body).await;
        assert_eq!(polled.0, 200);
        assert_eq!(farm.command("pause", &json!({})).await.0, 200);
        board.is_kept_from(2, "Widgets").await;
        farm.host.script(&scenario(seed));
        assert_eq!(farm.command("stop", &json!({})).await.0, 200);
        board.is_kept_from(2, "Widgets").await;
        assert!(item(&board.until(1, |_| true).await, TRIAGED).is_some());

        assert_eq!(farm.tear_down().await.0, 200);
        board.until(2, |poll| place(poll) == free).await;
        assert_eq!(farm.host.tracker_writes(), written);
        farm.inbox_of(0).await;
    }
}

#[tokio::test]
async fn of_two_run_starts_at_once_in_two_projects_only_one_runs() {
    let scenario = triage_scenario(facts(&[], &[]), &[CLAIM], json!({"until": "/never"}));
    let board = OneBoard::start(&scenario).await;
    let host = &board.farm.host;
    host.hold("gh");
    let open = async {
        wait_for(|| !host.held_calls().is_empty()).await;
        host.let_go();
    };

    let settings = run_settings();
    let (widgets, web, ()) = tokio::join!(
        board.command(1, "triage", &settings),
        board.command(2, "triage", &settings),
        open
    );

    let (winner, refused) = if widgets.0 == 200 {
        ("Widgets", &web)
    } else {
        ("Web", &widgets)
    };
    assert_eq!(
        (widgets.0.min(web.0), refused.0),
        (200, 409),
        "{widgets:?} {web:?}"
    );
    let error = refused.1["error"].as_str().unwrap();
    assert!(error.contains(&format!("project {winner} ")), "{error}");
    assert_eq!(host.tracker_writes(), [CLAIM]);
}

#[tokio::test]
async fn a_waiting_plant_keeps_its_work_item_from_the_other_project_and_starts_itself() {
    let board = OneBoard::start(&claimed_with_items(json!({"until": "/never"}), 100..101)).await;
    let farm = &board.farm;
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(1).await;

    board.start_run(2, "triage").await;
    let web = |state: &'static str| {
        move |poll: &Value| poll["runs"][TRIAGED.to_string()][0]["state"] == state
    };
    board.until(2, web("waiting")).await;
    board.until(1, |p| item(p, TRIAGED).is_none()).await;
    let (status, body) = farm.plant().await;
    assert_eq!(status, 409, "{body}");
    assert!(
        body["error"].as_str().unwrap().contains("project Web "),
        "{body}"
    );

    farm.stop_run(2).await;
    board.until(1, |p| item(p, TRIAGED).is_some()).await;
    board.start_run(2, "triage").await;
    farm.stop_run(1).await;
    board.until(2, web("running")).await;
}

#[tokio::test]
async fn a_plant_that_waited_from_before_the_rule_does_not_start_beside_another_run() {
    let scenario = claimed_with_items(json!({"until": "/never"}), 100..100);
    let board = OneBoard::start(&scenario).await;
    let mut farm = board.farm;
    assert_eq!(farm.plant().await.0, 200);
    farm.until_agents_started(1).await;
    assert_eq!(farm.command("pause", &json!({})).await.0, 200);
    drop(farm.host);
    let db = rusqlite::Connection::open(farm.data.path().join("agents_farm.sqlite")).unwrap();
    let waiting = "INSERT INTO runs (project_id, work_item, stage, state, claimed, tracker_url,
            run_settings, requested_at) VALUES (2, 41, 'triage', 'waiting', 0, ?1, ?2, 1)";
    db.execute(waiting, [OUR_URL, &run_settings().to_string()])
        .unwrap();

    farm.host = Host::start_with(farm.data.path(), scenario);

    let notice = farm.inbox_of(1).await.remove(0);
    assert_eq!(
        (&notice["reason"], &notice["project"]),
        (&json!("not started"), &json!(2))
    );
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("project Widgets "), "{body}");
    assert_eq!(farm.host.calls("claude").len(), 0);
}

#[tokio::test]
async fn a_removal_settles_the_plots_of_the_other_projects() {
    let board = OneBoard::start(&TriageFarm::held_scenario(
        json!({"verify": {"until": "/never"}}),
    ))
    .await;
    let farm = &board.farm;
    board.start_run(1, "work").await;
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    board.until(2, |p| item(p, TRIAGED).is_none()).await;
    // This ends the hold, since a removal is refused while there is one. No poll has seen it yet.
    std::fs::remove_dir_all(farm.worktree()).unwrap();
    let poll = board.until(2, |p| item(p, TRIAGED).is_some()).await;
    assert_eq!(poll["plots"], json!([null]));

    let (status, body) = remove(&farm.host, 1).await;

    assert_eq!(status, 200, "{body}");
    let poll = board.until(2, |_| true).await;
    assert_eq!(poll["plots"], json!([TRIAGED]));
}

#[tokio::test]
async fn a_run_under_an_old_tracker_url_hides_nothing_but_lets_no_second_one_start() {
    let scenario = with_widgets_too(TriageFarm::held_scenario(
        json!({"verify": {"until": "/never"}}),
    ));
    let board = OneBoard::start(&scenario).await;
    let farm = &board.farm;
    board.start_run(1, "work").await;
    board.until(2, |p| item(p, TRIAGED).is_none()).await;
    let read = async |url: &str| {
        git(farm.clone.path(), &["remote", "set-url", "origin", url]);
        let (status, body) = edit_project(&farm.host, 1, farm.clone.path(), url).await;
        assert_eq!(status, 200, "{body}");
    };

    read("https://github.com/acme/widgets").await;

    let poll = board.until(2, |p| item(p, TRIAGED).is_some()).await;
    assert_eq!(poll["plots"], json!([TRIAGED]));
    for (command, body) in [
        ("work", &run_settings()),
        ("move", &json!({"action": "send-back"})),
    ] {
        let (status, answer) = board.command(2, command, body).await;
        assert_eq!(status, 409, "{command}: {answer}");
        let error = answer["error"].as_str().unwrap();
        assert!(error.contains("project Widgets "), "{error}");
    }
    assert_eq!(farm.host.tracker_writes(), [""; 0]);

    read(OUR_URL).await;
    let poll = board.until(2, |p| item(p, TRIAGED).is_none()).await;
    assert_eq!(poll["plots"], json!([null]));
}

#[tokio::test]
async fn no_run_and_no_move_begins_while_another_project_moves_the_work_item() {
    let board = OneBoard::start(&move_scenario(facts(&[], &["kurokeita"]), &[])).await;
    let host = &board.farm.host;
    host.hold("gh");
    let (settings, send_back) = (run_settings(), json!({"action": "send-back"}));
    let limit = Duration::from_secs(5);
    let meanwhile = async {
        wait_for(|| !host.held_calls().is_empty()).await;
        let run = tokio::time::timeout(limit, board.command(2, "work", &settings)).await;
        let again = tokio::time::timeout(limit, board.command(2, "move", &send_back)).await;
        host.let_go();
        (run, again)
    };

    let (_, (run, again)) = tokio::join!(board.command(1, "move", &send_back), meanwhile);

    for (answer, why) in [(run, "is being moved"), (again, "is being moved already")] {
        let (status, body) = answer.expect("it waits for the tracker");
        assert_eq!(status, 409, "{body}");
        assert!(body["error"].as_str().unwrap().contains(why), "{body}");
    }
}

#[tokio::test]
async fn a_work_item_that_turned_hidden_in_one_project_does_not_come_back_in_the_other() {
    for by_a_run in [true, false] {
        let new = facts(&[], &[]);
        let board = OneBoard::start(&triage_scenario(new.clone(), &[], json!({}))).await;
        let farm = &board.farm;
        let claude = json!({"until": farm.fake_file("go"), "result": done()});
        let writes = [CLAIM, RELEASE];
        farm.host.script(&triage_scenario(new, &writes, claude));
        if by_a_run {
            board.start_run(1, "triage").await;
            farm.until_agents_started(1).await;
        }
        let hidden = triage_scenario(facts(&["wontfix"], &[]), &writes, json!({}));
        farm.host.script(&hidden);

        if by_a_run {
            std::fs::write(farm.fake_file("go"), "").unwrap();
            farm.until_run_is("finished").await;
        } else {
            let (status, body) = board.command(1, "refresh", &json!({})).await;
            assert_eq!(status, 200, "{body}");
        }

        for project in [1, 2] {
            let poll = board.until(project, |_| true).await;
            let state = item(&poll, TRIAGED).map(|w| &w["state"]);
            assert_eq!(state, None, "project {project}, by a run: {by_a_run}");
        }
    }
}

#[tokio::test]
async fn an_azure_devops_work_item_that_left_one_scope_stays_in_the_other_project() {
    let mut scenario = azure_run_scenario(&azure_seed("New", "", ""), &[], &json!({}));
    for call in scenario["az"].as_array_mut().unwrap() {
        let query = call["stdin"]["query"].as_str().unwrap_or_default();
        if query.contains(&format!("({IN_SPRINT}) AND [System.Id] = {SEED}")) {
            call["stdout"] = json!({"workItems": []}).to_string().into();
        }
    }
    for (command, body, answers) in [
        ("refresh", json!({}), 200),
        ("move", json!({"action": "ready-for-agent"}), 409),
    ] {
        let farm = AzureFarm::start(scenario.clone(), 600_000).await;
        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let project = azure_body(web.path(), &json!({"name": "Web"}));
        let added = send(reqwest::Method::POST, &farm.host, "/api/projects", &project).await;
        assert_eq!(added.0, 200, "{}", added.1);
        let polls = |s: &Value| ["1", "2"].map(|id| s["farm"]["polls"][id].clone());
        let lists = |s: &Value| polls(s).map(|poll| item(&poll, 1).is_some());
        snapshot_until(&farm.host, |s| lists(s) == [true, true]).await;

        let path = format!("/api/projects/1/work-items/{SEED}/{command}");
        let (status, answer) = send(reqwest::Method::POST, &farm.host, &path, &body).await;

        assert_eq!(status, answers, "{command}: {answer}");
        let snapshot = snapshot_until(&farm.host, |_| true).await;
        assert_eq!(lists(&snapshot), [false, true], "{command}");
    }
}

#[tokio::test]
async fn an_azure_devops_work_item_leaves_the_other_project_on_its_board() {
    for tracker_writes in ["on", "off"] {
        let seed = azure_seed("New", "", "");
        let writes = [az_update(&["--assigned-to", "me"], &seed)];
        let scenario = azure_run_scenario(&seed, &writes, &json!({"until": "/never"}));
        let runs = AzureRuns::start(scenario).await;
        let host = &runs.farm.host;
        let switch = format!("AGENTS_FARM_TRACKER_WRITES={tracker_writes}\n");
        std::fs::write(runs.fake_file(".env"), switch).unwrap();
        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = azure_body(web.path(), &json!({"name": "Web"}));
        let (status, body) = send(reqwest::Method::POST, host, "/api/projects", &body).await;
        assert_eq!(status, 200, "{body}");
        let web_until = async |done: fn(&Value) -> bool| {
            snapshot_until(host, |s| done(&s["farm"]["polls"]["2"])).await;
        };
        web_until(|p| item(p, 1).is_some()).await;

        let (status, body) = runs.command("triage", &run_settings()).await;
        assert_eq!(status, 200, "{body}");

        web_until(|p| p["status"] == "ok" && item(p, 1).is_none()).await;
        for (command, body) in [
            ("triage", &run_settings()),
            ("move", &json!({"action": "ready-for-agent"})),
        ] {
            let path = format!("/api/projects/2/work-items/{SEED}/{command}");
            let (status, answer) = send(reqwest::Method::POST, host, &path, body).await;
            assert_eq!(status, 409, "{command}: {answer}");
            let why = match (command, tracker_writes) {
                ("move", "off") => "Tracker writes are off",
                _ => "project Widgets ",
            };
            assert!(answer["error"].as_str().unwrap().contains(why), "{answer}");
        }
        let written = match tracker_writes {
            "on" => vec![json!(["--id", "1", "--assigned-to", "me"])],
            _ => vec![],
        };
        assert_eq!(runs.writes(), written);
    }
}

const IN_WEB: &str = "https://github.com/acme/web/pull/3";

#[tokio::test]
async fn each_project_counts_and_writes_only_the_pull_requests_of_its_own_repository() {
    for (pull_requests, states, moves) in [
        (
            vec![(true, PULL_REQUEST), (false, IN_WEB)],
            ["drafted", "ready-for-merge"],
            [
                ("publish", format!("pr ready {PULL_REQUEST}")),
                ("unpublish", format!("pr ready {IN_WEB} --undo")),
            ],
        ),
        // A repository that is no project of the factory counts in every one.
        (
            vec![
                (false, PULL_REQUEST),
                (false, IN_WEB),
                (true, IN_ANOTHER_REPO),
            ],
            ["drafted", "drafted"],
            [
                ("publish", format!("pr ready {IN_ANOTHER_REPO}")),
                ("publish", format!("pr ready {IN_ANOTHER_REPO}")),
            ],
        ),
    ] {
        let allowed = moves.each_ref().map(|(_, write)| write.as_str());
        let scenario = move_scenario(linked(&pull_requests), &allowed);
        let board = OneBoard::start(&scenario).await;
        for (project, state) in [1, 2].into_iter().zip(states) {
            let is = |p: &Value| item(p, TRIAGED).is_some_and(|w| w["state"] == state);
            board.until(project, is).await;
            let path = format!("/api/projects/{project}/work-items/{TRIAGED}/threads");
            let listed = board.farm.get(&path).await["pullRequests"].clone();
            let listed: Vec<_> = listed.as_array().unwrap().iter().collect();
            let listed: Vec<_> = listed.iter().map(|pr| pr["url"].clone()).collect();
            let other = if project == 1 { IN_WEB } else { PULL_REQUEST };
            let mut own: Vec<_> = pull_requests.iter().map(|(_, url)| json!(url)).collect();
            own.retain(|url| url != other);
            assert_eq!(listed, own, "project {project}");
        }

        let switch = board.farm.fake_file(".env");
        std::fs::write(&switch, "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
        for (project, (action, _)) in [1, 2].into_iter().zip(&moves) {
            let action = json!({ "action": action });
            assert_eq!(board.command(project, "move", &action).await.0, 409);
        }
        assert_eq!(board.farm.gh_writes(), [""; 0]);

        std::fs::write(&switch, "AGENTS_FARM_TRACKER_WRITES=on\n").unwrap();
        for (project, (action, _)) in [1, 2].into_iter().zip(&moves) {
            let action = json!({ "action": action });
            let (status, body) = board.command(project, "move", &action).await;
            assert_eq!(status, 200, "project {project}: {body}");
        }
        assert_eq!(board.farm.gh_writes(), moves.map(|(_, write)| write));
    }
}

#[tokio::test]
async fn a_merge_in_one_repository_ends_no_worktree_of_the_project_of_another() {
    let farm = TriageFarm::drafted(json!({})).await;
    let _web = farm.add_web().await;
    let head = farm.head_commit();
    let with_ours = |state: &str| {
        let mut facts = merged(&head);
        let nodes = &mut facts["closedByPullRequestsReferences"]["nodes"];
        let mut in_web = nodes[0].clone();
        in_web["url"] = IN_WEB.into();
        nodes[0]["state"] = state.into();
        nodes.as_array_mut().unwrap().push(in_web);
        facts
    };
    // Only the one of the other repository.
    let mut in_web = with_ours("MERGED");
    let nodes = &mut in_web["closedByPullRequestsReferences"]["nodes"];
    nodes.as_array_mut().unwrap().remove(0);

    farm.polled(&in_web).await;

    let notice = farm.teardown_notice().await;
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("not seen every pull request"), "{body}");
    assert!(farm.worktree().exists());

    // Its own is merged, and the other one is open now.
    let mut ours = with_ours("MERGED");
    ours["closedByPullRequestsReferences"]["nodes"][1]["state"] = "OPEN".into();
    farm.show(ours);
    wait_for(|| !farm.worktree().exists()).await;
}

impl TriageFarm {
    /// Its own pull request is merged, one in Web is `in_web`, and the work item is open again.
    fn reopened_beside(&self, in_web: &str) -> Value {
        let mut reopened = merged(&self.head_commit());
        reopened["state"] = "OPEN".into();
        let nodes = &mut reopened["closedByPullRequestsReferences"]["nodes"];
        let mut other = nodes[0].clone();
        other["url"] = IN_WEB.into();
        other["state"] = in_web.into();
        nodes.as_array_mut().unwrap().push(other);
        reopened
    }

    async fn keeps_its_worktree(&self, facts: &Value) {
        self.polled(facts).await;
        let poll = poll_until(&self.host, |_| true).await;
        let worktree = &poll["worktrees"][TRIAGED.to_string()];
        assert_eq!(worktree["tearingDown"], false, "{poll}");
        assert_eq!(self.inbox_of(1).await[0]["reason"], "run finished");
    }
}

#[tokio::test]
async fn no_teardown_waits_for_another_project_once_one_failed_on_the_devs_click() {
    let farm = TriageFarm::drafted(teardown_script("exit 1")).await;
    // The same tracker to the factory, but no call of the scenario, so each poll of Web fails.
    let _web = farm.add_web_on(&OUR_URL.to_uppercase()).await;
    let merged = farm.reopened_beside("OPEN");
    let awaited = async || {
        farm.polled(&merged).await;
        let poll = poll_until(&farm.host, |_| true).await;
        poll["worktrees"][TRIAGED.to_string()]["waitsFor"].clone()
    };
    assert_eq!(awaited().await, json!(["Web"]));

    // Its own polls fail too, so nothing looks at the work item again after the click.
    farm.host.script(&json!({}));
    poll_until(&farm.host, |p| p["status"] == "failed").await;
    assert_eq!(farm.tear_down().await.0, 200);
    let snapshot = snapshot_until(&farm.host, |s| {
        let mut inbox = s["inbox"].as_array().unwrap().iter();
        let worktree = &s["farm"]["polls"]["1"]["worktrees"][TRIAGED.to_string()];
        inbox.any(|n| n["reason"] == "teardown due") && worktree["tearingDown"] == false
    })
    .await;
    let worktree = &snapshot["farm"]["polls"]["1"]["worktrees"][TRIAGED.to_string()];
    assert_eq!(worktree["waitsFor"], Value::Null);

    assert_eq!(awaited().await, Value::Null);
    // The merge was read by now, but it is not what this Notice is about.
    let snapshot = snapshot_until(&farm.host, |_| true).await;
    let mut inbox = snapshot["inbox"].as_array().unwrap().iter();
    let notice = inbox.find(|n| n["reason"] == "teardown due").unwrap();
    let body = notice["body"].as_str().unwrap();
    assert!(body.contains("The teardown failed."), "{body}");
}

#[tokio::test]
async fn the_devs_tear_down_goes_through_while_the_unasked_one_waits_for_a_poll_that_keeps_failing()
{
    let farm = TriageFarm::drafted(json!({})).await;
    // Each poll of Web fails, as above.
    let _web = farm.add_web_on(&OUR_URL.to_uppercase()).await;
    farm.polled(&farm.reopened_beside("OPEN")).await;
    let snapshot = snapshot_until(&farm.host, |s| {
        s["farm"]["polls"]["2"]["status"] == "failed"
    })
    .await;
    let worktree = &snapshot["farm"]["polls"]["1"]["worktrees"][TRIAGED.to_string()];
    assert_eq!(worktree["waitsFor"], json!(["Web"]));
    assert!(farm.worktree().exists());

    assert_eq!(farm.tear_down().await.0, 200);

    let snapshot = snapshot_until(&farm.host, |s| {
        s["farm"]["polls"]["1"]["worktrees"] == json!({})
    })
    .await;
    assert!(!farm.worktree().exists(), "{snapshot}");
    assert_eq!(snapshot["farm"]["polls"]["2"]["status"], "failed");
    let mut inbox = snapshot["inbox"].as_array().unwrap().iter();
    assert!(inbox.all(|n| n["reason"] != "teardown due"), "{snapshot}");
}

#[tokio::test]
async fn a_teardown_waits_for_no_project_whose_left_out_pull_request_is_merged() {
    let farm = TriageFarm::drafted(json!({})).await;
    // Each poll of Web fails, as above.
    let _web = farm.add_web_on(&OUR_URL.to_uppercase()).await;
    farm.show(farm.reopened_beside("CLOSED"));
    let waits = |p: &Value| p["worktrees"][TRIAGED.to_string()]["waitsFor"] == json!(["Web"]);
    poll_until(&farm.host, waits).await;

    let merged = farm.reopened_beside("MERGED");
    let notes = farm.worktree().join("notes.md");
    std::fs::write(&notes, "mine").unwrap();
    farm.show(merged.clone());
    let due = |s: &Value| {
        let mut inbox = s["inbox"].as_array().unwrap().iter();
        inbox.find(|n| n["reason"] == "teardown due").cloned()
    };
    let notice = due(&snapshot_until(&farm.host, |s| due(s).is_some()).await).unwrap();
    poll_until(&farm.host, |p| {
        p["worktrees"][TRIAGED.to_string()]["waitsFor"] == Value::Null
    })
    .await;

    // The one of Web counts from here on. Its merge is the one that the Notice is about.
    std::fs::remove_file(&notes).unwrap();
    assert_eq!(remove(&farm.host, 2).await.0, 200);
    farm.polled(&merged).await;
    assert_eq!(farm.teardown_notice().await["id"], notice["id"]);
    assert!(farm.worktree().exists());
}

#[tokio::test]
async fn a_commit_that_only_a_merged_left_out_pull_request_holds_is_no_unsaved_work() {
    let farm = TriageFarm::drafted(json!({})).await;
    let _web = farm.add_web_on(&OUR_URL.to_uppercase()).await;
    let own_head = farm.head_commit();
    let commit = ["commit", "-q", "--allow-empty", "-m", "only in Web"];
    git(&farm.worktree(), &commit);
    let mut merged = farm.reopened_beside("MERGED");
    let nodes = &mut merged["closedByPullRequestsReferences"]["nodes"];
    nodes[0]["headRefOid"] = own_head.into();

    farm.show(merged);

    wait_for(|| !farm.worktree().exists()).await;
}

#[tokio::test]
async fn an_old_merge_stays_old_when_the_project_of_one_of_its_pull_requests_is_removed() {
    let farm = TriageFarm::drafted(json!({})).await;
    let _web = farm.add_web().await;
    let reopened = farm.reopened_beside("MERGED");
    let notes = farm.worktree().join("notes.md");
    std::fs::write(&notes, "mine").unwrap();
    farm.show(reopened.clone());
    farm.teardown_notice().await;
    std::fs::remove_file(&notes).unwrap();
    farm.work_again().await;

    assert_eq!(remove(&farm.host, 2).await.0, 200);

    farm.keeps_its_worktree(&reopened).await;
}

#[tokio::test]
async fn an_old_merge_stays_old_when_a_new_project_takes_over_what_was_closed_beside_it() {
    let farm = TriageFarm::drafted(json!({})).await;
    let mut reopened = farm.reopened_beside("CLOSED");
    farm.polled(&reopened).await;
    farm.work_again().await;

    let _web = farm.add_web().await;

    let is_read = |s: &Value| s["farm"]["polls"]["2"]["status"] == "ok";
    snapshot_until(&farm.host, is_read).await;
    farm.keeps_its_worktree(&reopened).await;

    // One that was only closed when the run began ends its worktree once it is merged.
    let nodes = &mut reopened["closedByPullRequestsReferences"]["nodes"];
    nodes[1]["state"] = "MERGED".into();
    assert_eq!(remove(&farm.host, 2).await.0, 200);
    farm.show(reopened);
    wait_for(|| !farm.worktree().exists()).await;
}

#[tokio::test]
async fn an_old_merge_stays_old_when_a_new_project_takes_over_one_of_its_pull_requests() {
    let farm = TriageFarm::drafted(json!({})).await;
    let reopened = farm.reopened_beside("MERGED");
    let notes = farm.worktree().join("notes.md");
    std::fs::write(&notes, "mine").unwrap();
    farm.show(reopened.clone());
    farm.teardown_notice().await;
    std::fs::remove_file(&notes).unwrap();
    farm.work_again().await;

    let _web = farm.add_web().await;

    let is_read = |s: &Value| s["farm"]["polls"]["2"]["status"] == "ok";
    snapshot_until(&farm.host, is_read).await;
    farm.keeps_its_worktree(&reopened).await;
}

/// Pull requests, each with its state, on a work item of the dev's.
fn linked_in(pull_requests: &[(&str, &str)]) -> Value {
    let urls: Vec<_> = pull_requests.iter().map(|(_, url)| (false, *url)).collect();
    let mut facts = linked(&urls);
    let nodes = &mut facts["closedByPullRequestsReferences"]["nodes"];
    for (node, (state, _)) in nodes.as_array_mut().unwrap().iter_mut().zip(pull_requests) {
        node["state"] = (*state).into();
    }
    facts
}

#[tokio::test]
async fn a_linked_pull_request_holds_its_work_item_for_the_project_of_its_repository() {
    let of_nobody = ("OPEN", IN_ANOTHER_REPO);
    for (pull_requests, kept_from) in [
        (&[("OPEN", PULL_REQUEST)][..], Some((2, "Widgets"))),
        (&[("CLOSED", PULL_REQUEST)], Some((2, "Widgets"))),
        (&[("MERGED", IN_WEB), of_nobody], Some((1, "Web"))),
        (&[("CLOSED", PULL_REQUEST), ("OPEN", IN_WEB)], None),
        (&[of_nobody], None),
    ] {
        let board = OneBoard::start(&move_scenario(linked_in(pull_requests), &[])).await;
        let host = &board.farm.host;
        let switch = board.farm.fake_file(".env");
        for tracker_writes in ["off", "on"] {
            std::fs::write(
                &switch,
                format!("AGENTS_FARM_TRACKER_WRITES={tracker_writes}\n"),
            )
            .unwrap();
            for project in [1, 2] {
                let Some((_, holder)) = kept_from.filter(|(kept, _)| *kept == project) else {
                    board.until(project, |p| item(p, TRIAGED).is_some()).await;
                    continue;
                };
                board.is_kept_from(project, holder).await;
                let send_back = json!({"action": "send-back"});
                let (status, body) = board.command(project, "move", &send_back).await;
                assert_eq!(status, 409, "{body}");
                let why = match tracker_writes {
                    "on" => "a linked pull request is in the repository of that project",
                    _ => "Tracker writes are off",
                };
                assert!(body["error"].as_str().unwrap().contains(why), "{body}");
            }
        }

        host.script(&move_scenario(facts(&[], &["kurokeita"]), &[]));
        for project in [1, 2] {
            let path = format!("/api/projects/{project}/poll");
            let polled = send(reqwest::Method::POST, host, &path, &json!({})).await;
            assert_eq!(polled.0, 200);
        }
        for project in [1, 2] {
            let poll = board.until(project, |p| item(p, TRIAGED).is_some()).await;
            assert_eq!(poll["plots"], json!([TRIAGED]), "project {project}");
        }
        assert_eq!(board.farm.gh_writes(), [""; 0]);
    }
}

#[tokio::test]
async fn a_pull_request_that_no_poll_has_seen_yet_refuses_a_start_and_a_move() {
    let free = move_scenario(facts(&[], &["kurokeita"]), &[]);
    let held = move_scenario(linked(&[(false, PULL_REQUEST)]), &[]);
    let board = OneBoard::start(&free).await;
    let (farm, web) = (&board.farm, board.web.path());
    let refused = |(status, body): (u16, Value)| {
        assert_eq!(status, 409, "{body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains("project Widgets "), "{error}");
    };
    let settings = run_settings();
    // With an earlier run, the worktree that the next one cuts counts at once.
    board.start_run(2, "work").await;
    farm.stop_run(1).await;
    let torn_down = board.command(2, "teardown", &json!({})).await;
    assert_eq!(torn_down.0, 200, "{}", torn_down.1);
    board.until(2, |p| p["worktrees"] == json!({})).await;
    let [begun, go] = ["begun", "go"].map(|name| farm.fake_file(name));
    let upload =
        format!("touch '{begun}'; while ! test -f '{go}'; do sleep 0.02; done; git-upload-pack");
    git(web, &["config", "remote.origin.uploadpack", &upload]);
    let link = async {
        wait_for(|| Path::new(&begun).exists()).await;
        farm.host.script(&held);
        std::fs::write(&go, "").unwrap();
    };

    let (during_the_cut, ()) = tokio::join!(board.command(2, "work", &settings), link);

    refused(during_the_cut);
    assert_eq!(git(web, &["branch", "--list", "*/41-*"]), "");
    assert_eq!(git(web, &["worktree", "list"]).lines().count(), 1);
    for command in ["triage", "work"] {
        refused(board.command(2, command, &settings).await);
    }
    let poll = board.until(2, |_| true).await;
    assert!(item(&poll, TRIAGED).is_some(), "still as polled");
    refused(
        board
            .command(2, "move", &json!({"action": "send-back"}))
            .await,
    );
    let poll = board.until(2, |p| item(p, TRIAGED).is_none()).await;
    let runs = poll["runs"][TRIAGED.to_string()].as_array().unwrap();
    assert_eq!(runs.len(), 1, "only the earlier one");
    assert_eq!(farm.gh_writes(), [""; 0]);
}

#[tokio::test]
async fn a_waiting_plant_does_not_start_once_a_pull_request_of_another_project_is_linked() {
    let board = OneBoard::start(&claimed_with_items(json!({"until": "/never"}), 100..101)).await;
    let farm = &board.farm;
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(1).await;
    board.start_run(2, "work").await;
    let in_widgets = move_scenario(linked(&[(false, PULL_REQUEST)]), &[]);
    farm.host.script(&beside(in_widgets, 100..101));

    farm.stop_run(1).await;

    let notice = farm.inbox_of(1).await.remove(0);
    let about = ["reason", "project", "workItem"].map(|field| &notice[field]);
    assert_eq!(about, [&json!("not started"), &json!(2), &json!(TRIAGED)]);
    let body = notice["body"].as_str().unwrap();
    let why = "project Widgets holds #41: a linked pull request ";
    assert!(body.contains(why), "{body}");
    let poll = board.until(2, |_| true).await;
    assert_eq!(poll["runs"][TRIAGED.to_string()][0]["state"], "stopped");
    assert_eq!(farm.host.calls("claude").len(), 1, "only the one of #100");
    assert_eq!(farm.gh_writes(), [""; 0]);
}

#[tokio::test]
async fn a_project_that_gets_another_repository_lets_go_of_what_the_old_one_held() {
    let scenario = move_scenario(linked(&[(false, IN_WEB)]), &[]);
    let board = OneBoard::start(&scenario).await;
    let poll = board.until(1, |p| item(p, TRIAGED).is_none()).await;
    assert_eq!(poll["plots"], json!([null]));
    let web = board.web.path();
    let origin = "https://github.com/acme/site.git";
    git(web, &["remote", "set-url", "origin", origin]);

    let (status, body) = edit_project(&board.farm.host, 2, web, OUR_URL).await;

    assert_eq!(status, 200, "{body}");
    for project in [1, 2] {
        let poll = board.until(project, |_| true).await;
        assert_eq!(poll["plots"], json!([TRIAGED]), "project {project}");
        assert!(item(&poll, TRIAGED).is_some(), "project {project}");
    }
}

#[tokio::test]
async fn a_worktree_holds_beside_the_pull_request_of_another_project_until_it_is_gone() {
    let stages = json!({"verify": {"until": "/never"}});
    let board = OneBoard::start(&TriageFarm::held_scenario(stages.clone())).await;
    let farm = &board.farm;
    board.start_run(1, "work").await;
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    let in_web = linked(&[(false, IN_WEB)]);
    farm.host
        .script(&triage_scenario(in_web, &[], working(stages)));
    for project in [1, 2] {
        let path = format!("/api/projects/{project}/poll");
        let polled = send(reqwest::Method::POST, &farm.host, &path, &json!({})).await;
        assert_eq!(polled.0, 200);
        board.until(project, |p| item(p, TRIAGED).is_some()).await;
    }

    board.start_run(1, "work").await;

    let (status, body) = board.command(2, "work", &run_settings()).await;
    assert_eq!(status, 409, "{body}");
    let why = "it has an unfinished run";
    assert!(body["error"].as_str().unwrap().contains(why), "{body}");
    farm.stop_run(2).await;
    let (status, body) = farm.tear_down().await;
    assert_eq!(status, 200, "{body}");
    board.until(1, |p| item(p, TRIAGED).is_none()).await;
    let poll = board.until(2, |_| true).await;
    assert!(item(&poll, TRIAGED).is_some());
}

const IN_AZURE_PROJECT: &str = "00000000-0000-0000-0000-000000000001";

/// Work item 1 with pull requests, each with the last digit of its repository: 2 is the one of the
/// farm and 3 is Web. An active one says whether it is a draft.
fn azure_linked(pull_requests: &[(u8, Option<bool>)], writes: &[Value]) -> Value {
    azure_linked_to(azure_seed("Committed", "", "me"), pull_requests, writes)
}

fn azure_linked_to(
    mut seed: Value,
    pull_requests: &[(u8, Option<bool>)],
    writes: &[Value],
) -> Value {
    let repository = |n: u8| format!("00000000-0000-0000-0000-00000000000{n}");
    let numbered = || (1..).zip(pull_requests);
    let links = numbered().map(|(number, (of, _))| {
        let path = format!("{IN_AZURE_PROJECT}%2f{}%2f{number}", repository(*of));
        json!({"rel": "ArtifactLink", "url": format!("vstfs:///Git/PullRequestId/{path}")})
    });
    seed["items"]["value"][0]["relations"] = links.collect();
    let active = numbered().filter_map(|(number, (_, is_draft))| {
        Some(json!({"pullRequestId": number, "isDraft": (*is_draft)?}))
    });
    seed["prs"] = active.collect();
    let mut scenario = azure_run_scenario(&seed, writes, &json!({}));
    for (name, of) in [("agents-farm", 2), ("web", 3)] {
        let show = ["repos", "show", "--project", "agents-farm", "--repository"];
        let shown = json!({"id": repository(of), "project": {"id": IN_AZURE_PROJECT}});
        let show = az_call(&[&show[..], &[name]].concat(), Value::Null, &shown);
        scenario["az"].as_array_mut().unwrap().insert(0, show);
    }
    scenario
}

#[tokio::test]
async fn a_linked_azure_devops_pull_request_holds_its_work_item_for_the_project_of_its_repository()
{
    for (pull_requests, kept_from) in [
        (&[(2, Some(false))][..], Some((2, "Widgets"))),
        // Not in the list of the active ones, so it is closed.
        (&[(2, None)], Some((2, "Widgets"))),
        (&[(3, None), (4, Some(false))], Some((1, "Web"))),
        (&[(2, None), (3, Some(true))], None),
        (&[(4, Some(false))], None),
    ] {
        let runs = AzureRuns::start(azure_linked(pull_requests, &[])).await;
        let host = &runs.farm.host;
        std::fs::write(runs.fake_file(".env"), "AGENTS_FARM_TRACKER_WRITES=off\n").unwrap();
        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = azure_body(web.path(), &json!({"name": "Web"}));
        let (status, body) = send(reqwest::Method::POST, host, "/api/projects", &body).await;
        assert_eq!(status, 200, "{body}");
        let until = async |shown: [bool; 2]| {
            let is = |s: &Value| {
                ["1", "2"].map(|id| {
                    let poll = &s["farm"]["polls"][id];
                    (poll["status"] == "ok").then(|| item(poll, 1).is_some())
                }) == shown.map(Some)
            };
            snapshot_until(host, is).await;
        };
        let kept = kept_from.map(|(project, _)| project);

        until([1, 2].map(|project| kept != Some(project))).await;

        if let Some((project, holder)) = kept_from {
            let path = format!("/api/projects/{project}/work-items/{SEED}/triage");
            let answer = send(reqwest::Method::POST, host, &path, &run_settings()).await;
            assert_eq!(answer.0, 409, "{}", answer.1);
            let why = format!("project {holder} holds #1: a linked pull request ");
            let error = answer.1["error"].as_str().unwrap();
            assert!(error.contains(&why), "{error}");
        }
        host.script(&azure_linked(&[], &[]));
        until([true, true]).await;
        assert_eq!(runs.writes(), [json!(null); 0]);
    }
}

/// The pull requests before and after an edit at the same moment, and whether a write of Widgets still
/// fits: the open one of Web does not count there, but alone it holds the work item for Web.
type Overtaken = (
    &'static [(u8, Option<bool>)],
    &'static [(u8, Option<bool>)],
    bool,
);
const OVERTAKEN: [Overtaken; 2] = [
    (
        &[(2, None), (3, Some(true))],
        &[(2, None), (3, Some(true))],
        true,
    ),
    (&[], &[(3, Some(true))], false),
];

async fn azure_runs_beside_web(scenario: Value) -> (AzureRuns, tempfile::TempDir) {
    let runs = AzureRuns::start(scenario).await;
    let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
    let body = azure_body(web.path(), &json!({"name": "Web"}));
    let host = &runs.farm.host;
    let added = send(reqwest::Method::POST, host, "/api/projects", &body).await;
    assert_eq!(added.0, 200, "{}", added.1);
    snapshot_until(host, |s| s["farm"]["polls"]["2"]["status"] == "ok").await;
    (runs, web)
}

#[tokio::test]
async fn a_run_start_that_an_edit_overtakes_counts_only_the_pull_requests_of_its_project() {
    let stale = json!({"value": {"Message": "VS403351: Test Operation for path /rev"}});
    let claude = json!({"until": "/never"});
    let claimed = with_rev(azure_seed("Committed", "ready-for-agent", "me"), 4);
    let undo = [set_field("AssignedTo", ""), set_field("State", "New")];
    for (before, after, fits) in OVERTAKEN {
        let writes = [
            az_update(&CLAIM_AND_COMMIT, &claimed),
            then(az_patch(4, &[set_tags("")], 412, &stale), "edited.json"),
        ];
        let seed = azure_seed("New", "ready-for-agent", "");
        let mut scenario = azure_linked_to(seed, before, &writes);
        scenario["claude"]
            .as_object_mut()
            .unwrap()
            .extend(claude.as_object().unwrap().clone());
        let (runs, _web) = azure_runs_beside_web(scenario).await;
        let last = if fits { &[set_tags("")][..] } else { &undo };
        let retry = [az_patch(5, last, 200, &json!({}))];
        let mut edited = azure_linked_to(with_rev(claimed.clone(), 5), after, &retry);
        edited["claude"]
            .as_object_mut()
            .unwrap()
            .extend(claude.as_object().unwrap().clone());
        runs.put("edited.json", &edited);

        let (status, body) = runs.command("work", &run_settings()).await;

        assert_eq!(status, if fits { 200 } else { 502 }, "{body}");
        assert_eq!(runs.writes()[2..], [json!(last)]);
    }
}

#[tokio::test]
async fn a_move_that_an_edit_overtakes_counts_only_the_pull_requests_of_its_project() {
    let stale = json!({"value": {"Message": "VS403351: Test Operation for path /rev"}});
    for (action, seed, change) in [
        (
            "ready-for-agent",
            azure_seed("New", "", ""),
            set_tags("ready-for-agent"),
        ),
        (
            "new",
            azure_seed("New", "ready-for-agent", ""),
            set_tags(""),
        ),
        (
            "send-back",
            azure_seed("Committed", "", "me"),
            set_field("State", "New"),
        ),
    ] {
        for (before, after, fits) in OVERTAKEN {
            let change = [change.clone()];
            let overtaken = then(az_patch(3, &change, 412, &stale), "edited.json");
            let scenario = azure_linked_to(seed.clone(), before, &[overtaken]);
            let (runs, _web) = azure_runs_beside_web(scenario).await;
            let retry = [az_patch(4, &change, 200, &json!({}))];
            let edited = azure_linked_to(with_rev(seed.clone(), 4), after, &retry);
            runs.put("edited.json", &edited);

            let (status, body) = runs.move_to(action).await;

            assert_eq!(status, if fits { 200 } else { 502 }, "{action}: {body}");
            assert_eq!(runs.writes().len(), if fits { 2 } else { 1 }, "{action}");
        }
    }
}

#[tokio::test]
async fn an_azure_devops_project_holds_from_the_moment_another_one_joins_its_tracker() {
    let args = ["repos", "pr", "update", "--id", "1", "--draft", "false"];
    let publishes = [az_call(&args, Value::Null, &json!({}))];
    for (pull_request, is_from_an_older_version) in [
        ((2, Some(true)), true),
        ((2, None), true),
        ((2, Some(true)), false),
    ] {
        let scenario = azure_linked(&[pull_request], &publishes);
        let farm = AzureFarm::start(scenario, 600_000).await;
        poll_until(&farm.host, |p| p["status"] == "ok").await;
        if is_from_an_older_version {
            let db = rusqlite::Connection::open(farm.data.path().join("agents_farm.sqlite"));
            let forget = "UPDATE projects SET repo_id = NULL";
            db.unwrap().execute(forget, []).unwrap();
        }

        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = azure_body(web.path(), &json!({"name": "Web"}));
        let added = send(reqwest::Method::POST, &farm.host, "/api/projects", &body).await;
        assert_eq!(added.0, 200, "{}", added.1);

        let is_read = |s: &Value| s["farm"]["polls"]["2"]["status"] == "ok";
        let snapshot = snapshot_until(&farm.host, is_read).await;
        assert_eq!(item(&snapshot["farm"]["polls"]["2"], 1), None);
        for (command, body) in [
            ("move", json!({"action": "publish"})),
            ("work", run_settings()),
        ] {
            let path = format!("/api/projects/2/work-items/{SEED}/{command}");
            let answer = send(reqwest::Method::POST, &farm.host, &path, &body).await;
            assert_eq!(answer.0, 409, "{command}: {}", answer.1);
            let error = answer.1["error"].as_str().unwrap();
            assert!(error.contains("project Widgets holds #1"), "{error}");
        }
        assert_eq!(farm.host.calls("az").len(), 0);
    }
}

#[tokio::test]
async fn a_save_neither_fails_nor_hangs_on_the_repository_of_another_project() {
    for never_answers in [false, true] {
        let mut scenario = azure_linked(&[], &[]);
        let data = tempfile::tempdir().unwrap();
        let clone = clone_with_origin(Some(AZURE_ORIGIN));
        let interval = ("AGENTS_FARM_POLL_INTERVAL_MS", 600_000);
        let env = [TRACKER_TIMEOUT, interval];
        let host = Host::start_with_env(data.path(), scenario.clone(), &env);
        let farm = AzureFarm { host, clone, data };
        assert_eq!(farm.save(reqwest::Method::POST, "", json!({})).await.0, 200);
        poll_until(&farm.host, |p| p["status"] == "ok").await;
        let db = rusqlite::Connection::open(farm.data.path().join("agents_farm.sqlite"));
        let forget = "UPDATE projects SET repo_id = NULL";
        db.unwrap().execute(forget, []).unwrap();
        if never_answers {
            farm.host.hang_after("az", "--repository agents-farm");
        } else {
            let calls = scenario["az"].as_array_mut().unwrap();
            let is_of_widgets = |c: &Value| c["args"][1] == "show" && c["args"][5] == "agents-farm";
            calls.retain(|call| !is_of_widgets(call));
            farm.host.script(&scenario);
        }

        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = azure_body(web.path(), &json!({"name": "Web"}));
        let started = std::time::Instant::now();
        let (status, body) = send(reqwest::Method::POST, &farm.host, "/api/projects", &body).await;

        assert_eq!((status, &body["warning"]), (200, &Value::Null), "{body}");
        let waited = started.elapsed();
        if never_answers {
            assert!(waited >= Duration::from_millis(TRACKER_TIMEOUT.1));
        }
        // The call that never answers would take 60 s.
        assert!(waited < Duration::from_secs(30), "{waited:?}");
    }
}

#[tokio::test]
async fn each_azure_devops_project_counts_only_the_pull_requests_of_its_own_repository() {
    let update = |id: &str, draft: &str| {
        let args = ["repos", "pr", "update", "--id", id, "--draft", draft];
        az_call(&args, Value::Null, &json!({}))
    };
    let writes = [
        update("1", "false"),
        update("2", "true"),
        update("3", "true"),
    ];
    // The third one is in a repository that is no project of the factory.
    let pull_requests = [(2, Some(true)), (3, Some(false)), (4, Some(false))];
    let runs = AzureRuns::start(azure_linked(&pull_requests, &writes)).await;
    let host = &runs.farm.host;
    runs.until("drafted", false).await;
    host.let_go();
    host.hold("az");
    let count = |what: &str| host.held_calls().matches(what).count();
    let polls = async |more: usize| {
        let all = count("--resource workItemTypes ") + more;
        wait_for(|| count("--resource workItemTypes ") >= all).await;
    };
    polls(3).await;
    assert_eq!(count("repos show"), 0, "alone on its tracker");

    let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
    let body = azure_body(web.path(), &json!({"name": "Web"}));
    let (status, body) = send(reqwest::Method::POST, host, "/api/projects", &body).await;
    assert_eq!(status, 200, "{body}");

    let states = |s: &Value| {
        ["1", "2"].map(|id| {
            let poll = &s["farm"]["polls"][id];
            item(poll, 1).map_or(Value::Null, |w| w["state"].clone())
        })
    };
    snapshot_until(host, |s| states(s) == ["drafted", "ready-for-merge"]).await;
    polls(6).await;
    // The auth check of the new project. That of the first one has read its repository too.
    assert_eq!(count("repos show"), 1);

    let switch = runs.fake_file(".env");
    let web_move = format!("/api/projects/2/work-items/{SEED}/move");
    let unpublish = json!({"action": "unpublish"});
    for (tracker_writes, answers) in [("off", 409), ("on", 200)] {
        let setting = format!("AGENTS_FARM_TRACKER_WRITES={tracker_writes}\n");
        std::fs::write(&switch, setting).unwrap();
        assert_eq!(runs.move_to("publish").await.0, answers);
        let moved = send(reqwest::Method::POST, host, &web_move, &unpublish).await;
        assert_eq!(moved.0, answers, "{}", moved.1);
        if tracker_writes == "off" {
            assert_eq!(runs.writes(), [json!(null); 0]);
        }
    }
    let written = [("1", "false"), ("2", "true"), ("3", "true")];
    let written = written.map(|(id, draft)| json!(["--id", id, "--draft", draft]));
    assert_eq!(runs.writes(), written);
}

/// `scenario` with what a poll of Web finds, which has an area of its own. `None` is a poll that fails.
fn with_web(mut scenario: Value, listed: Option<&[i64]>) -> Value {
    let cellar = "([System.AreaPath] UNDER 'agents-farm\\Cellar' \
        AND [System.IterationPath] = @CurrentIteration)";
    let of_me = format!("{cellar} AND [System.AssignedTo] = @Me");
    let calls = scenario["az"].as_array_mut().unwrap();
    if let Some(found) = listed {
        calls.push(wiql(cellar, 0, 1, found));
        calls.push(wiql(cellar, 0, 5_000, found));
        calls.push(wiql(&of_me, 0, 5_000, found));
    }
    scenario
}

#[tokio::test]
async fn a_waiting_plant_starts_or_ends_only_once_the_project_of_a_pull_request_was_polled() {
    let present_state = "#1 cannot be worked on in its present state";
    let in_web = "The project Web holds #1: a linked pull request";
    // `None` is a Plant that starts. A cut-off one left the worktree of its start behind.
    for (pull_requests, listed, is_cut_off, ends_with) in [
        (&[(3, None)][..], &[][..], false, None),
        (&[(3, None)], &[], true, None),
        (&[(3, None)], &[SEED], false, Some(in_web)),
        (&[(3, Some(false))], &[], false, Some(present_state)),
        // Its own one is closed, so only the open one of Web can keep it from the start.
        (&[(2, None), (3, Some(false))], &[SEED], false, None),
        (
            &[(2, None), (3, Some(false))],
            &[],
            false,
            Some(present_state),
        ),
    ] {
        let mut runs = AzureRuns::start(with_web(azure_linked(&[], &[]), Some(&[]))).await;
        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = json!({"name": "Web", "areaPath": "agents-farm\\Cellar"});
        let body = azure_body(web.path(), &body);
        let host = &runs.farm.host;
        let added = send(reqwest::Method::POST, host, "/api/projects", &body).await;
        assert_eq!(added.0, 200, "{}", added.1);
        snapshot_until(host, |s| s["farm"]["polls"]["2"]["status"] == "ok").await;
        runs.farm.host.child.kill().unwrap();
        runs.farm.host.child.wait().unwrap();
        let data = runs.farm.data.path();
        let db = rusqlite::Connection::open(data.join("agents_farm.sqlite")).unwrap();
        let waiting = "INSERT INTO runs (project_id, work_item, stage, state, claimed, tracker_url,
                run_settings, requested_at) VALUES (1, 1, 'verify', 'waiting', 0, ?1, ?2, 1)";
        db.execute(waiting, [AZURE_URL, &run_settings().to_string()])
            .unwrap();
        let clone = runs.farm.clone.path();
        let worktree = worktree_in(clone, data, "work", (1, "acme-agents-farm"));
        if is_cut_off {
            let path = worktree.to_str().unwrap();
            git(clone, &["worktree", "add", "-q", "-b", "earlier", path]);
            let made = worktree.metadata().unwrap();
            let inode = std::os::unix::fs::MetadataExt::ino(&made);
            let folder = json!({"inode": inode, "created": made.created().ok()});
            let cut = json!({"clone_path": clone, "branch": null, "folder": folder});
            let written = json!({"claimed": false, "untagged": [], "moved": null});
            let begun = json!({"cut": cut, "written": written}).to_string();
            db.execute("UPDATE runs SET begun = ?1", [begun]).unwrap();
            let earlier = "INSERT INTO runs (id, project_id, work_item, stage, state, claimed,
                    tracker_url, branch) VALUES (0, 1, 1, 'verify', 'stopped', 0, ?1, 'earlier')";
            db.execute(earlier, [AZURE_URL]).unwrap();
        }
        let linked = |title: &str| {
            let mut seed = azure_seed("Committed", "", "me");
            seed["items"]["value"][0]["fields"]["System.Title"] = title.into();
            let mut scenario = azure_linked_to(seed, pull_requests, &[]);
            scenario["claude"]["until"] = "/never".into();
            scenario
        };

        runs.farm.host = Host::start_with(data, with_web(linked("restarted"), None));

        let host = &runs.farm.host;
        snapshot_until(host, |s| s["farm"]["polls"]["2"]["status"] == "failed").await;
        // The second title comes a poll later, so a Plant that does not wait is through by then.
        let run_in = |poll: &Value| {
            let mut listed = poll["runs"]["1"].as_array().into_iter().flatten();
            listed
                .find(|run| run["id"] == 1)
                .map(|r| r["state"].clone())
        };
        for title in ["restarted", "one more"] {
            host.script(&with_web(linked(title), None));
            let is_shown = |p: &Value| item(p, 1).is_some_and(|w| w["title"] == title);
            poll_until(host, |p| is_shown(p) || run_in(p) == Some(json!("stopped"))).await;
        }
        wait_for(|| !worktree.exists()).await;
        // While it starts, or only takes back what the cut-off start left, it is not listed.
        let is_listed = |s: &Value| run_in(&s["farm"]["polls"]["1"]).is_some();
        let snapshot = snapshot_until(host, is_listed).await;
        let run = run_in(&snapshot["farm"]["polls"]["1"]);
        let case = format!("{pull_requests:?}, cut off: {is_cut_off}");
        let waiting = Some(json!("waiting"));
        assert_eq!(run, waiting, "{case}: {}", snapshot["inbox"]);
        assert_eq!(snapshot["farm"]["farmhands"]["busy"], json!([]));
        let mut inbox = snapshot["inbox"].as_array().unwrap().iter();
        assert!(inbox.all(|n| n["reason"] == "poll failed"), "{snapshot}");

        host.script(&with_web(linked("polled"), Some(listed)));

        let Some(why) = ends_with else {
            wait_for(|| host.calls("claude").len() == 1).await;
            runs.until_run_is("running").await;
            continue;
        };
        let is_over = |n: &Value| n["reason"] == "not started";
        let snapshot =
            snapshot_until(host, |s| s["inbox"].as_array().unwrap().iter().any(is_over)).await;
        let mut inbox = snapshot["inbox"].as_array().unwrap().iter();
        let notice = inbox.find(|n| is_over(n)).unwrap();
        assert!(notice["body"].as_str().unwrap().contains(why), "{notice}");
        runs.until_run_is("stopped").await;
        assert_eq!(host.calls("claude").len(), 0);
    }
}

#[tokio::test]
async fn a_start_and_a_send_back_are_refused_until_the_project_of_an_open_pull_request_was_polled()
{
    let linked = linked_in(&[("CLOSED", PULL_REQUEST), ("OPEN", IN_WEB)]);
    let scenario = triage_scenario(linked, &[RELEASE], json!({"until": "/never"}));
    let mut scenario = beside(scenario, 100..101);
    let farm = TriageFarm::start(&scenario).await;
    // The same tracker to the factory, but no call of the scenario, so each poll of Web fails.
    let _web = farm.add_web_on(&OUR_URL.to_uppercase()).await;
    farm.until("working", false).await;
    let refused = |(status, body): (u16, Value)| {
        let why = "#41 waits for the first good poll of Web: until then nobody knows whether a \
             linked pull request counts for this project";
        assert_eq!((status, &body["error"]), (409, &json!(why)));
    };

    refused(farm.work().await);
    refused(farm.move_to("send-back").await);
    // Not even a place in the line.
    assert_eq!(save_limit(&farm.host, json!(1)).await.0, 200);
    assert_eq!(farm.plant_item(100).await.0, 200);
    farm.until_agents_started(1).await;
    refused(farm.work().await);

    let poll = farm.until("working", false).await;
    assert_eq!(poll["runs"][TRIAGED.to_string()], Value::Null, "{poll}");
    assert_eq!(farm.gh_writes(), [""; 0]);

    // Its own polls fail too, so an answer that needs the tracker would be another error.
    farm.host.script(&json!({}));
    poll_until(&farm.host, |p| p["status"] == "failed").await;
    refused(farm.move_to("send-back").await);

    let gh = scenario["gh"].as_array_mut().unwrap();
    let in_capitals = gh.iter().map(|call| {
        let args = call["args"].to_string();
        let args = args.replace("owner=kurokeita", "owner=KUROKEITA");
        let args = args.replace("name=agents_farm", "name=AGENTS_FARM");
        let args: Value = serde_json::from_str(&args).unwrap();
        json!({"args": args, "stdout": call["stdout"]})
    });
    let in_capitals: Vec<_> = in_capitals.collect();
    gh.extend(in_capitals);
    farm.host.script(&scenario);
    snapshot_until(&farm.host, |s| s["farm"]["polls"]["2"]["status"] == "ok").await;

    let (status, body) = farm.move_to("send-back").await;
    assert_eq!(status, 200, "{body}");
    farm.stop_run(1).await;
    let (status, body) = farm.work().await;
    assert_eq!(status, 200, "{body}");
}

#[tokio::test]
async fn an_unasked_teardown_waits_until_the_project_of_an_unmerged_pull_request_was_polled() {
    // `None` is a pull request whose own read fails, or a Web whose poll never succeeds.
    for (state, own, in_web, listed, is_kept) in [
        ("Done", "abandoned", Some("active"), Some(&[][..]), true),
        ("Committed", "completed", Some("active"), Some(&[]), true),
        ("Done", "completed", Some("active"), Some(&[SEED]), false),
        ("Done", "completed", Some("abandoned"), Some(&[SEED]), false),
        ("Done", "completed", None, Some(&[SEED]), false),
        ("Done", "completed", Some("active"), None, false),
        ("Done", "completed", Some("completed"), Some(&[]), false),
    ] {
        let push = format!("git push -q -u origin {SEED_BRANCH}");
        let claude = working(json!({"implement": {"run": COMMIT}, "draft-pr": {"run": push}}));
        let started = azure_run_scenario(&azure_seed("Committed", "", "me"), &[], &claude);
        let mut runs = AzureRuns::start(started).await;
        assert_eq!(runs.command("work", &run_settings()).await.0, 200);
        runs.until_run_is("finished").await;
        let (clone, data) = (runs.farm.clone.path(), runs.farm.data.path());
        let worktree = worktree_in(clone, data, "work", (1, "acme-agents-farm"));
        let head = git(&worktree, &["rev-parse", "HEAD"]);
        let show = |id: &str, status: &str| {
            let shown = json!({"pullRequestId": id.parse::<i64>().unwrap(), "status": status,
                "isDraft": false, "lastMergeSourceCommit": {"commitId": head}});
            az_call(&["repos", "pr", "show", "--id", id], Value::Null, &shown)
        };
        let mut shows = vec![show("1", own)];
        shows.extend(in_web.map(|status| show("2", status)));
        shows.push(show("3", "completed"));
        // Its own one is closed, and the other two are in Web.
        let reviewed = |title: &str| {
            let mut seed = azure_seed(state, "", "me");
            seed["items"]["value"][0]["fields"]["System.Title"] = title.into();
            let is_draft = (in_web == Some("active")).then_some(false);
            azure_linked_to(seed, &[(2, None), (3, is_draft), (3, None)], &shows)
        };
        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = json!({"name": "Web", "areaPath": "agents-farm\\Cellar"});
        let body = azure_body(web.path(), &body);
        let host = &runs.farm.host;
        // The first host never sees the pull requests: without Web it would count the open one as its own.
        let unlinked = azure_linked_to(azure_seed("Committed", "", "me"), &[], &[]);
        host.script(&with_web(unlinked, Some(&[])));
        let added = send(reqwest::Method::POST, host, "/api/projects", &body).await;
        assert_eq!(added.0, 200, "{}", added.1);
        snapshot_until(host, |s| s["farm"]["polls"]["2"]["status"] == "ok").await;

        runs.farm.host.child.kill().unwrap();
        runs.farm.host.child.wait().unwrap();
        runs.farm.host = Host::start_with(data, with_web(reviewed("restarted"), None));

        // The second title comes a poll later, so the host is through with the first poll.
        let host = &runs.farm.host;
        let until_title = async |title: &str| {
            let is_shown = |p: &Value| item(p, 1).is_some_and(|w| w["title"] == title);
            poll_until(host, is_shown).await
        };
        until_title("restarted").await;
        if in_web == Some("completed") {
            wait_for(|| !worktree.exists()).await;
            let snapshot = snapshot_until(host, |_| true).await;
            assert_ne!(snapshot["farm"]["polls"]["2"]["status"], "ok");
            continue;
        }
        host.script(&with_web(reviewed("one more"), None));
        let poll = until_title("one more").await;
        assert_eq!(poll["worktrees"]["1"]["tearingDown"], false, "{poll}");
        assert!(worktree.exists(), "{state}, {in_web:?}");
        let snapshot =
            snapshot_until(host, |s| s["farm"]["polls"]["2"]["status"] == "failed").await;
        let mut inbox = snapshot["inbox"].as_array().unwrap().iter();
        let is_told = inbox.any(|n| n["reason"] == "teardown due");
        assert_eq!(is_told, own == "abandoned", "{own}: {}", snapshot["inbox"]);
        let held = if is_told { Value::Null } else { json!(["Web"]) };
        poll_until(host, |p| p["worktrees"]["1"]["waitsFor"] == held).await;
        let db = rusqlite::Connection::open(data.join("agents_farm.sqlite")).unwrap();
        let stored = db.query_row("SELECT COUNT(*) FROM merges", [], |r| r.get(0));
        assert_eq!(stored, Ok(0), "{own}");
        if is_told {
            continue;
        }
        if listed.is_none() {
            assert_eq!(runs.command("teardown", &json!({})).await.0, 200);
            wait_for(|| !worktree.exists()).await;
            continue;
        }

        // Every look from here on is a later one of the same wait. No call waits, but each is logged.
        host.let_go();
        host.hold("az");
        for title in ["looked at", "looked at again"] {
            host.script(&with_web(reviewed(title), None));
            until_title(title).await;
        }
        let reads = ["1", "2", "3"].map(|id| {
            let read = format!("repos pr show --id {id} ");
            host.held_calls().matches(&read).count()
        });
        assert_eq!((reads[0], reads[2]), (0, 0), "merged ones, {in_web:?}");
        // One that is closed but not merged can be opened again and merged.
        assert_eq!(reads[1] > 0, in_web != Some("active"), "{in_web:?}");

        host.script(&with_web(reviewed("polled"), listed));
        snapshot_until(host, |s| s["farm"]["polls"]["2"]["status"] == "ok").await;
        if is_kept {
            until_title("polled").await;
            host.script(&with_web(reviewed("polled again"), listed));
            let poll = until_title("polled again").await;
            assert_eq!(poll["worktrees"]["1"]["tearingDown"], false, "{poll}");
            assert_eq!(poll["worktrees"]["1"]["waitsFor"], Value::Null, "{poll}");
            assert_eq!(item(&poll, 1).unwrap()["state"], "ready-for-merge");
            assert!(worktree.exists());
        } else {
            wait_for(|| !worktree.exists()).await;
        }
    }
}

#[tokio::test]
async fn a_notice_from_a_failed_read_of_a_merge_goes_away_once_the_waiting_teardown_reads_it() {
    for (state, stopped_by, says) in [
        ("Done", None, "not seen every pull request"),
        ("Committed", Some("It was Done."), "open again"),
    ] {
        let push = format!("git push -q -u origin {SEED_BRANCH}");
        let claude = working(json!({"implement": {"run": COMMIT}, "draft-pr": {"run": push}}));
        let started = azure_run_scenario(&azure_seed("Committed", "", "me"), &[], &claude);
        let runs = AzureRuns::start(started).await;
        assert_eq!(runs.command("work", &run_settings()).await.0, 200);
        runs.until_run_is("finished").await;
        let (clone, data) = (runs.farm.clone.path(), runs.farm.data.path());
        let worktree = worktree_in(clone, data, "work", (1, "acme-agents-farm"));
        let head = git(&worktree, &["rev-parse", "HEAD"]);
        let db = rusqlite::Connection::open(data.join("agents_farm.sqlite")).unwrap();
        db.execute("UPDATE runs SET stopped_by = ?1", [stopped_by])
            .unwrap();
        // The poll of Web fails, so the teardown waits for it.
        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = json!({"name": "Web", "areaPath": "agents-farm\\Cellar"});
        let body = azure_body(web.path(), &body);
        let host = &runs.farm.host;
        let added = send(reqwest::Method::POST, host, "/api/projects", &body).await;
        assert_eq!(added.0, 200, "{}", added.1);
        // Its own two are merged, and the last one is in Web. The read of any not in `readable` fails.
        let show = |title: &str, readable: &[i64]| {
            let mut seed = azure_seed(state, "", "me");
            seed["items"]["value"][0]["fields"]["System.Title"] = title.into();
            let shows = readable.iter().map(|id| {
                let shown = json!({"pullRequestId": id, "status": "completed",
                    "isDraft": false, "lastMergeSourceCommit": {"commitId": head}});
                let show = ["repos", "pr", "show", "--id", &id.to_string()];
                az_call(&show, Value::Null, &shown)
            });
            let shows: Vec<_> = shows.collect();
            host.script(&azure_linked_to(
                seed,
                &[(2, None), (2, None), (3, None)],
                &shows,
            ));
        };
        let due = |s: &Value| {
            let mut inbox = s["inbox"].as_array().unwrap().iter();
            inbox.find(|n| n["reason"] == "teardown due").cloned()
        };

        show("one fails", &[1]);
        let notice = due(&snapshot_until(host, |s| due(s).is_some()).await).unwrap();
        let body = notice["body"].as_str().unwrap();
        assert!(body.contains(says), "{body}");

        // The second title comes a poll later, so the host is through with the first poll.
        for title in ["the other one fails", "it fails again"] {
            show(title, &[2]);
            let is_shown = |p: &Value| item(p, 1).is_some_and(|w| w["title"] == title);
            poll_until(host, is_shown).await;
        }
        let snapshot = snapshot_until(host, |_| true).await;
        assert_eq!(
            due(&snapshot).map(|n| n["id"].clone()),
            Some(notice["id"].clone())
        );

        show("both are read", &[1, 2]);
        let waits =
            |s: &Value| s["farm"]["polls"]["1"]["worktrees"]["1"]["waitsFor"] == json!(["Web"]);
        let snapshot = snapshot_until(host, waits).await;
        assert_eq!(due(&snapshot), None, "{state}");
        assert!(worktree.exists());
    }
}

#[tokio::test]
async fn a_done_work_item_with_only_a_left_out_pull_request_gets_no_notice_before_the_poll_of_its_project()
 {
    // `None` is a Web whose poll never succeeds.
    for (in_web, listed, is_torn_down) in [
        ("completed", Some(&[SEED][..]), false),
        ("active", Some(&[]), false),
        ("completed", Some(&[]), true),
        ("completed", None, true),
    ] {
        let push = format!("git push -q -u origin {SEED_BRANCH}");
        let claude = working(json!({"implement": {"run": COMMIT}, "draft-pr": {"run": push}}));
        let started = azure_run_scenario(&azure_seed("Committed", "", "me"), &[], &claude);
        let runs = AzureRuns::start(started).await;
        assert_eq!(runs.command("work", &run_settings()).await.0, 200);
        runs.until_run_is("finished").await;
        let (clone, data) = (runs.farm.clone.path(), runs.farm.data.path());
        let worktree = worktree_in(clone, data, "work", (1, "acme-agents-farm"));
        let head = git(&worktree, &["rev-parse", "HEAD"]);
        let web = clone_with_origin(Some(&format!("{AZURE_URL}/_git/web")));
        let body = json!({"name": "Web", "areaPath": "agents-farm\\Cellar"});
        let body = azure_body(web.path(), &body);
        let host = &runs.farm.host;
        // The save reads the id of Web's repository. Without it the pull request would count here.
        let unlinked = azure_linked_to(azure_seed("Committed", "", "me"), &[], &[]);
        host.script(&with_web(unlinked, None));
        let added = send(reqwest::Method::POST, host, "/api/projects", &body).await;
        assert_eq!(added.0, 200, "{}", added.1);
        let show = |title: &str, listed: Option<&[i64]>| {
            let mut seed = azure_seed("Done", "", "me");
            seed["items"]["value"][0]["fields"]["System.Title"] = title.into();
            let shown = json!({"pullRequestId": 1, "status": in_web, "isDraft": false,
                "lastMergeSourceCommit": {"commitId": head}});
            let shown = az_call(&["repos", "pr", "show", "--id", "1"], Value::Null, &shown);
            let is_draft = (in_web == "active").then_some(false);
            let linked = azure_linked_to(seed, &[(3, is_draft)], &[shown]);
            host.script(&with_web(linked, listed));
        };
        let due = |s: &Value| {
            let mut inbox = s["inbox"].as_array().unwrap().iter();
            inbox.find(|n| n["reason"] == "teardown due").cloned()
        };

        // The second title comes a poll later, so the host is through with the first poll.
        for title in ["done", "still done"] {
            show(title, None);
            let is_shown = |p: &Value| item(p, 1).is_some_and(|w| w["title"] == title);
            poll_until(host, is_shown).await;
        }
        let snapshot =
            snapshot_until(host, |s| s["farm"]["polls"]["2"]["status"] == "failed").await;
        assert_eq!(due(&snapshot), None, "{in_web}, {listed:?}");
        let kept = &snapshot["farm"]["polls"]["1"]["worktrees"]["1"];
        assert_eq!(kept["tearingDown"], false, "{in_web}, {listed:?}");
        assert_eq!(kept["waitsFor"], json!(["Web"]), "{in_web}, {listed:?}");

        if listed.is_none() {
            assert_eq!(runs.command("teardown", &json!({})).await.0, 200);
        } else {
            show("polled", listed);
        }
        if is_torn_down {
            wait_for(|| !worktree.exists()).await;
            continue;
        }
        let notice = due(&snapshot_until(host, |s| due(s).is_some()).await).unwrap();
        let body = notice["body"].as_str().unwrap();
        assert!(body.contains("not seen every pull request"), "{body}");
        assert!(worktree.exists(), "{in_web}, {listed:?}");
        poll_until(host, |p| p["worktrees"]["1"]["waitsFor"] == Value::Null).await;
    }
}

#[tokio::test]
async fn a_project_alone_on_its_tracker_makes_no_call_for_the_rule_of_the_others() {
    let claude = working(json!({"verify": {"until": "/never"}}));
    let scenario = triage_scenario(facts(&[], &[]), &[CLAIM, RELEASE], claude);
    let farm = TriageFarm::start_polling(&scenario, 600_000).await;
    // Nothing waits, but every call is logged, reads too.
    farm.host.let_go();
    for fake in ["gh", "az", "curl"] {
        farm.host.hold(fake);
    }

    assert_eq!(farm.work().await.0, 200);
    assert_eq!(farm.command("stop", &json!({})).await.0, 200);
    assert_eq!(farm.tear_down().await.0, 200);
    poll_until(&farm.host, |poll| poll["worktrees"] == json!({})).await;

    let calls = farm.host.held_calls().replace(ISSUES_QUERY, "…");
    let calls: Vec<&str> = calls.lines().collect();
    let read = format!(
        "api graphql -F number={TRIAGED} -f owner=kurokeita -f name=agents_farm \
         -f operationName=OneIssue -f query=…"
    );
    let [claim, release] = [CLAIM, RELEASE]
        .map(|change| format!("issue edit {TRIAGED} --repo kurokeita/agents_farm {change}"));
    assert_eq!(calls, [&read, &read, &claim, &release, &read, &read]);
}
