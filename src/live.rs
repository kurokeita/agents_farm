//! What the opt-in live suite and the fixture refresh share. The cases are ignored tests in a `live`
//! module under the code that they check, so they send what the factory sends. See AGENTS.md.

use std::any::Any;
use std::future::poll_fn;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::pin::pin;
use std::task::Poll;
use std::time::Duration;

use rusqlite::Connection;
use serde_json::{Value, json};

use crate::projects::AppState;
use crate::tracker_writes;
use crate::work_items::WorkItem;

pub mod recording;

const OPT_IN: &str = "AGENTS_FARM_LIVE";
const PRIVATE_NAMES: &str = "AGENTS_FARM_LIVE_PRIVATE_NAMES";
/// In what a case writes, so its undo finds it again.
pub const MARK: &str = "agents-farm-live-suite";

fn opted_in(value: Option<&str>) -> bool {
    value == Some("1")
}

/// Every live case begins with this or with `place`, before it starts any process.
pub fn require_opt_in() {
    assert!(
        opted_in(std::env::var(OPT_IN).ok().as_deref()),
        "Refused: a live case uses your logins, costs tokens and can write to a tracker. Use \
         `pnpm live` with {OPT_IN}=1."
    );
}

fn named(value: Option<String>) -> Option<String> {
    let value = value?.trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// `None` is a place that the dev has not set up, so the case is over.
pub fn place(variable: &str) -> Option<String> {
    require_opt_in();
    let place = named(std::env::var(variable).ok());
    if place.is_none() {
        skipped(&format!("{variable} is not set"));
    }
    place
}

/// `scripts/live.mjs` lists these lines again at the end.
pub fn skipped(why: &str) {
    println!("SKIPPED: {why}");
}

/// What a real CLI did, where the spec leaves the answer open. Listed again too.
pub fn finding(what: &str) {
    println!("FINDING: {what}");
}

pub fn can_write() -> bool {
    require_opt_in();
    let on = tracker_writes::are_on();
    if !on {
        skipped("tracker writes are off");
    }
    on
}

/// A second of plain green, made with ffmpeg, since a tracker may refuse bytes that are no video.
pub fn clip() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fakes/fixtures/clip.webm")
}

/// All that an agent used, as the last result in its stream log counts it.
pub fn tokens(log: &str) -> u64 {
    const COUNTS: [&str; 4] = [
        "inputTokens",
        "outputTokens",
        "cacheReadInputTokens",
        "cacheCreationInputTokens",
    ];
    let lines = log.lines().rev();
    let mut lines = lines.filter_map(|line| serde_json::from_str::<Value>(line).ok());
    let last = lines.find(|line| line["type"] == "result" && line["modelUsage"].is_object());
    let last = last.unwrap_or_default();
    let models = last["modelUsage"].as_object().into_iter().flatten();
    models
        .flat_map(|(_, used)| COUNTS.map(|count| used[count].as_u64().unwrap_or(0)))
        .sum()
}

fn message(panic: &(dyn Any + Send)) -> &str {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
    text.unwrap_or("no message")
}

/// Runs the tracker writes of a case, and then `undo` whether the case failed or not. `writes` names
/// what stays behind when the undo fails.
// shortcut: a killed test process undoes nothing, so a case that finds the leftovers has to refuse.
pub async fn undone(
    writes: &str,
    case: impl Future<Output = ()>,
    undo: impl Future<Output = Result<(), String>>,
) {
    let mut case = pin!(case);
    let ran = poll_fn(
        |cx| match catch_unwind(AssertUnwindSafe(|| case.as_mut().poll(cx))) {
            Ok(polled) => polled.map(Ok),
            Err(panic) => Poll::Ready(Err(panic)),
        },
    )
    .await;
    if let Err(e) = undo.await {
        let failed = match &ran {
            Ok(()) => String::new(),
            Err(panic) => format!(" The case itself failed too: {}", message(&**panic)),
        };
        panic!("LEFT BEHIND, undo it by hand: {writes}. The undo failed: {e}.{failed}");
    }
    if let Err(panic) = ran {
        resume_unwind(panic);
    }
}

/// Whether an undo put back what a run start or a move changes.
pub fn is_restored(before: &WorkItem, now: &WorkItem) -> Result<(), String> {
    let facts = |item: &WorkItem| {
        let mut labels = item.labels.clone();
        labels.sort();
        let state = item.place.as_ref().map(|place| place.state.clone());
        json!([item.owner, labels, state])
    };
    let (before, now) = (facts(before), facts(now));
    (before == now)
        .then_some(())
        .ok_or_else(|| format!("it was {before} and is {now}"))
}

/// Whether the poll Notice for `error` tells the dev to log in.
pub fn reads_as_logged_out(error: &str) -> bool {
    let db = Connection::open_in_memory().unwrap();
    let state = AppState::new(db, "unused".into(), Duration::ZERO, Duration::ZERO, 24);
    state.report_poll(1, Some(error)).unwrap();
    json!(state.inbox())[0]["reason"] == "auth failed"
}

/// Names that no fixture may hold. The check knows only addresses, and an employer can be named
/// without one.
fn private_names(value: Option<String>) -> Result<Vec<String>, String> {
    let value = value.unwrap_or_default();
    let names: Vec<_> = value.split(',').map(|name| name.trim().into()).collect();
    if names.iter().any(String::is_empty) {
        return Err(format!(
            "Refused: name your employer and your user name in {PRIVATE_NAMES}, with commas in \
             between, so that the check can look for them."
        ));
    }
    Ok(names)
}

/// Call it before the recording, which costs tokens: it refuses when the check could not do its work.
pub fn names_to_check() -> Vec<String> {
    require_opt_in();
    let names = private_names(std::env::var(PRIVATE_NAMES).ok());
    let mut names = names.unwrap_or_else(|refused| panic!("{refused}"));
    names.push(std::env::var("HOME").expect("HOME is not set"));
    names
}

pub fn replace_fixture(name: &str, recording: &str, private_names: &[String]) {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let (fixtures, candidates) = (root.join("fakes/fixtures"), root.join("target/live"));
    recording::replace_fixture(&fixtures, &candidates, name, recording, private_names)
        .unwrap_or_else(|e| panic!("{e}"));
    println!("recorded {name} again");
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn only_a_1_opts_in() {
        assert!(opted_in(Some("1")));
        for value in [None, Some(""), Some("0"), Some("true")] {
            assert!(!opted_in(value));
        }
    }

    /// Programs that only leave a mark, in place of all that a case or the script could start.
    fn marking_programs(folder: &Path) -> std::path::PathBuf {
        let mark = folder.join("started");
        for program in [
            "claude", "gh", "az", "curl", "git", "bash", "ps", "kill", "cargo",
        ] {
            let file = folder.join(program);
            let script = format!("#!/bin/sh\necho {program} >> '{}'\n", mark.display());
            std::fs::write(&file, script).unwrap();
            std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755)).unwrap();
        }
        mark
    }

    #[test]
    fn no_live_case_starts_anything_without_the_opt_in() {
        let folder = tempfile::tempdir().unwrap();
        let mark = marking_programs(folder.path());

        let ran = Command::new(std::env::current_exe().unwrap())
            .args(["live::", "--ignored"])
            .env_clear()
            .env("PATH", folder.path())
            .env("HOME", folder.path())
            .env("AGENTS_FARM_LIVE_GITHUB_ISSUE", "1")
            .env("AGENTS_FARM_LIVE_GITHUB_PULL_REQUEST", "2")
            .env(
                "AGENTS_FARM_LIVE_AZURE_URL",
                "https://dev.azure.com/acme/farm",
            )
            .env(PRIVATE_NAMES, "Initech")
            .output()
            .unwrap();

        let out = String::from_utf8_lossy(&ran.stdout);
        assert!(!ran.status.success(), "{out}");
        assert!(out.contains(" 0 passed; "), "{out}");
        let cases = out.matches("... FAILED").count();
        assert!(cases > 20, "{out}");
        assert_eq!(out.matches("Refused: ").count(), cases, "{out}");
        assert_eq!(out.matches("AGENTS_FARM_LIVE=1").count(), cases, "{out}");
        assert!(!mark.exists(), "{:?}", std::fs::read_to_string(mark));
    }

    #[test]
    fn the_script_says_what_it_touches_and_starts_nothing_without_the_opt_in() {
        let folder = tempfile::tempdir().unwrap();
        let mark = marking_programs(folder.path());
        let path = std::env::var("PATH").unwrap();
        for (filter, touches) in [("live::", "standing"), ("live::refresh_", "fakes/fixtures")] {
            let ran = Command::new("node")
                .args(["scripts/live.mjs", filter])
                .current_dir(env!("CARGO_MANIFEST_DIR"))
                .env("PATH", format!("{}:{path}", folder.path().display()))
                .env_remove(OPT_IN)
                .output()
                .unwrap();

            let out = String::from_utf8_lossy(&ran.stdout);
            assert_eq!(ran.status.code(), Some(1), "{out}");
            assert!(out.contains(touches) && out.contains("tokens"), "{out}");
            let refused = String::from_utf8_lossy(&ran.stderr);
            assert!(refused.contains("AGENTS_FARM_LIVE=1"), "{refused}");
        }
        assert!(!mark.exists(), "{:?}", std::fs::read_to_string(mark));
    }

    #[test]
    fn a_blank_place_is_a_missing_one() {
        assert_eq!(named(None), None);
        assert_eq!(named(Some(" ".into())), None);
        assert_eq!(named(Some(" 7 ".into())).as_deref(), Some("7"));
    }

    #[test]
    fn a_refresh_needs_the_private_names() {
        let names = |value: &str| private_names(Some(value.into()));
        assert!(private_names(None).unwrap_err().contains(PRIVATE_NAMES));
        assert!(names("").is_err());
        // An empty name would be found on every line.
        assert!(names("Initech,").is_err());
        assert_eq!(names("Initech, ann").unwrap(), ["Initech", "ann"]);
    }

    #[test]
    fn the_last_result_counts_the_tokens_of_every_model() {
        let result = |input: u64| {
            json!({"type": "result", "modelUsage": {
                "haiku": {"inputTokens": input, "outputTokens": 20, "cacheReadInputTokens": 300,
                    "cacheCreationInputTokens": 4000, "costUSD": 1},
                "sonnet": {"outputTokens": 50_000}}})
        };
        let log = format!("{}\nnot json\n{}\n{{}}\n", result(1), result(5));
        assert_eq!(tokens(&log), 54_325);
        assert_eq!(tokens("{\"type\":\"result\"}"), 0);
        assert_eq!(tokens(""), 0);
    }

    /// The panic of a case, if any, and whether its undo ran.
    async fn undo_of(fails: bool, undo: Result<(), String>) -> (Option<String>, bool) {
        let ran = Arc::new(AtomicBool::new(false));
        let undoing = ran.clone();
        let case = async move {
            tokio::task::yield_now().await;
            assert!(!fails, "no such label");
        };
        let undo = async move {
            undoing.store(true, Ordering::Relaxed);
            undo
        };
        let ended = tokio::spawn(undone("the claim on #7", case, undo)).await;
        let panic = ended.err().map(|e| message(&*e.into_panic()).to_string());
        (panic, ran.load(Ordering::Relaxed))
    }

    #[tokio::test]
    async fn a_case_is_undone_also_when_it_fails_halfway() {
        assert_eq!(undo_of(false, Ok(())).await, (None, true));
        let (panic, undone) = undo_of(true, Ok(())).await;
        assert_eq!((panic.as_deref(), undone), (Some("no such label"), true));
    }

    #[tokio::test]
    async fn a_failed_undo_names_what_is_left_behind() {
        for fails in [false, true] {
            let (panic, _) = undo_of(fails, Err("HTTP 500".into())).await;
            let panic = panic.unwrap();
            assert!(panic.contains("LEFT BEHIND"), "{panic}");
            assert!(panic.contains("the claim on #7"), "{panic}");
            assert!(panic.contains("HTTP 500"), "{panic}");
            assert_eq!(panic.contains("no such label"), fails, "{panic}");
        }
    }

    #[test]
    fn a_login_problem_is_told_from_another_error() {
        assert!(reads_as_logged_out("gh: Bad credentials (HTTP 401)"));
        assert!(!reads_as_logged_out("HTTP 502"));
    }
}
