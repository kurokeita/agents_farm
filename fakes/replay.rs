use serde_json::Value;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

pub fn scenario() -> Option<PathBuf> {
    std::env::var_os("AGENTS_FARM_FAKE_SCENARIO").map(PathBuf::from)
}

pub fn calls(scenario: Option<&Path>, tool: &str) -> Vec<Value> {
    let Some(path) = scenario else {
        return Vec::new();
    };
    let text = std::fs::read_to_string(path).expect("read the scenario");
    let mut all: Value = serde_json::from_str(&text).expect("parse the scenario");
    match all[tool].take() {
        Value::Array(calls) => calls,
        _ => Vec::new(),
    }
}

pub fn record(scenario: &Path, call: &Value) {
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(scenario.with_file_name("calls.jsonl"))
        .expect("open calls.jsonl");
    file.write_all(format!("{call}\n").as_bytes())
        .expect("write to calls.jsonl");
}

pub fn answer(hit: &Value) -> ! {
    let text = |key: &str| hit[key].as_str().unwrap_or_default().as_bytes().to_vec();
    let mut stdout = std::io::stdout();
    // A caller that was killed reads nothing, so a failed write is no error.
    let _ = stdout.write_all(&text("stdout"));
    let _ = stdout.flush();
    let _ = std::io::stderr().write_all(&text("stderr"));
    std::process::exit(hit["exit"].as_i64().unwrap_or(0) as i32)
}
