use std::io::{ErrorKind, Result};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use crate::projects::AppState;

const NAME: &str = "AGENTS_FARM_TRACKER_WRITES";
pub const ARE_OFF: &str = "Tracker writes are off";

/// Read again on every call, so a change needs no restart.
pub fn are_on() -> bool {
    let file = std::env::var("AGENTS_FARM_ENV_FILE").map(std::fs::read_to_string);
    is_on(file.ok(), std::env::var(NAME).ok())
}

/// Whether the host may run `command`. Logs one that it may not.
pub fn allow(command: &str) -> bool {
    let on = are_on();
    if !on {
        eprintln!("tracker writes are off, skipped: {command}");
    }
    on
}

/// Tells the dev about each switch, in the log and on every open page.
pub async fn watch(state: Arc<AppState>) {
    loop {
        let on = state.tracker_writes.load(Ordering::Relaxed);
        eprintln!("tracker writes are {}", if on { "on" } else { "off" });
        while are_on() == on {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        state.tracker_writes.store(!on, Ordering::Relaxed);
        let _ = state.changes.send(());
    }
}

/// The file's line wins over the environment. Any value but `on` is off, so a typo never writes to
/// a tracker.
fn is_on(file: Option<Result<String>>, environment: Option<String>) -> bool {
    let line = match file {
        Some(Ok(text)) => last_value(&text),
        Some(Err(e)) if e.kind() != ErrorKind::NotFound => return false,
        _ => None,
    };
    line.or(environment).is_none_or(|v| v == "on")
}

fn last_value(env_file: &str) -> Option<String> {
    env_file.lines().rev().find_map(|line| {
        let line = line.trim();
        let (name, value) = line
            .strip_prefix("export ")
            .unwrap_or(line)
            .split_once('=')?;
        let value = value.split('#').next().unwrap_or_default().trim();
        (name.trim() == NAME).then(|| value.trim_matches(['"', '\'']).to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_line_of_the_env_file_wins() {
        assert_eq!(last_value("AGENTS_FARM_PORT=1\n"), None);
        assert_eq!(last_value("# AGENTS_FARM_TRACKER_WRITES=off"), None);
        let twice =
            "AGENTS_FARM_TRACKER_WRITES=on\nexport AGENTS_FARM_TRACKER_WRITES = \"off\" # now";
        assert_eq!(last_value(twice).as_deref(), Some("off"));
    }

    #[test]
    fn the_environment_counts_when_the_file_does_not_say() {
        let line = |value| Some(Ok(format!("{NAME}={value}")));
        let missing = || Some(Err(ErrorKind::NotFound.into()));
        let off = || Some("off".to_string());
        assert!(is_on(None, None));
        assert!(is_on(missing(), None));
        assert!(!is_on(missing(), off()));
        assert!(!is_on(Some(Ok("OTHER=1".into())), off()));
        assert!(is_on(line("on"), off()));
        assert!(!is_on(line("offf"), None));
        assert!(!is_on(Some(Err(ErrorKind::PermissionDenied.into())), None));
    }
}
