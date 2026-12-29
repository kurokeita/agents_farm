//! Fake `gh`. Put a link named `gh` to the binary `fake_gh` first on PATH and point
//! AGENTS_FARM_FAKE_SCENARIO at a JSON file:
//!   {"gh": [{"args": ["repo", "view", "a/b"], "stdout": "{}", "stderr": "", "exit": 0}]}
//! A call replays the first entry whose args equal its own, exactly. Any other call exits 99.
//! "until": "/path/to/file" in an entry holds its answer back until that file exists, and
//! makes "/path/to/file.asked" first.
//! Every `gh issue edit`, `gh label create`, `gh pr create`, `gh pr ready` and `gh pr comment` also lands
//! in calls.jsonl beside the scenario, so a test can read the writes. So does a `gh api` with the field
//! `body=@-`, with its stdin as `input`.
//! Compiled, since a test run makes thousands of calls and each start of `node` costs 50 ms.

#[path = "replay.rs"]
mod replay;

use serde_json::json;
use std::fs::OpenOptions;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let scenario = replay::scenario();
    let calls = replay::calls(scenario.as_deref(), "gh");
    if let Some(scenario) = &scenario {
        let writes = ["edit", "create", "ready", "comment"];
        if argv
            .get(1)
            .is_some_and(|verb| writes.contains(&verb.as_str()))
        {
            replay::record(scenario, &json!({ "gh": argv }));
        }
        if argv.iter().any(|arg| arg == "body=@-") {
            let mut input = String::new();
            std::io::stdin()
                .read_to_string(&mut input)
                .expect("read stdin");
            replay::record(scenario, &json!({ "gh": argv, "input": input }));
        }
    }
    let args = json!(argv);
    let Some(hit) = calls.iter().find(|call| call["args"] == args) else {
        eprintln!("fake gh: unscripted call: gh {}", argv.join(" "));
        std::process::exit(99)
    };
    if let Some(until) = hit["until"].as_str() {
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(format!("{until}.asked"))
            .expect("make the .asked file");
        // It gives up after a minute, since nobody ends the one of a factory that was killed.
        for _ in 0..3000 {
            if Path::new(until).exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    replay::answer(hit)
}
