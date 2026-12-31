//! Fake `az`. Put a link named `az` to the binary `fake_az` first on PATH and point
//! AGENTS_FARM_FAKE_SCENARIO at a JSON file:
//!   {"az": [{"args": ["repos", "show"], "stdin": {"ids": [1]}, "stdout": "{}", "stderr": "", "exit": 0}]}
//! A call replays the first entry whose args equal its own, exactly, and whose `stdin`, if it has
//! one, equals the JSON that the call got. Any other call exits 99.
//! An entry with `"then": "next.json"` puts that file in place of the scenario when it is replayed, so
//! a write can change what the next reads find.
//! Every `update`, `create`, `batch` and new `pullRequestThreads` or `pullRequestThreadComments` also
//! lands in calls.jsonl beside the scenario, with its stdin as `input`, so a test can read the writes.
//! Compiled, since a test run makes thousands of calls and each start of `node` costs 50 ms.

#[path = "replay.rs"]
mod replay;

use serde_json::{Value, json};
use std::io::Read;

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut input = String::new();
    std::io::stdin()
        .read_to_string(&mut input)
        .expect("read stdin");
    let scenario = replay::scenario();
    let calls = replay::calls(scenario.as_deref(), "az");
    let mut writes = vec!["update", "create", "batch"];
    if !input.is_empty() {
        writes.extend(["pullRequestThreads", "pullRequestThreadComments"]);
    }
    let sent = || -> Value { serde_json::from_str(&input).expect("parse stdin") };
    if let Some(scenario) = &scenario
        && argv.iter().any(|arg| writes.contains(&arg.as_str()))
    {
        let input = if input.is_empty() {
            Value::Null
        } else {
            sent()
        };
        replay::record(scenario, &json!({ "az": argv, "input": input }));
    }
    let args = json!(argv);
    let hit = calls.iter().find(|call| {
        let wants = &call["stdin"];
        call["args"] == args && (wants.is_null() || !input.is_empty() && *wants == sent())
    });
    let Some(hit) = hit else {
        eprintln!("fake az: unscripted call: az {} < {input}", argv.join(" "));
        std::process::exit(99)
    };
    if let (Some(scenario), Some(then)) = (&scenario, hit["then"].as_str()) {
        std::fs::rename(scenario.with_file_name(then), scenario).expect("swap the scenario");
    }
    replay::answer(hit)
}
