use std::io::ErrorKind;

const NAME: &str = "AGENTS_FARM_TRACKER_WRITES";

/// Read again on every call, so a change needs no restart. Any value but `on` is off, so a typo
/// never writes to a tracker.
pub fn are_on() -> bool {
    let value = match std::env::var("AGENTS_FARM_ENV_FILE") {
        Ok(file) => match std::fs::read_to_string(file) {
            Ok(text) => last_value(&text),
            Err(e) => return e.kind() == ErrorKind::NotFound,
        },
        Err(_) => std::env::var(NAME).ok(),
    };
    value.is_none_or(|v| v == "on")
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
        let read = |text| last_value(text);
        assert_eq!(read("AGENTS_FARM_PORT=1\n"), None);
        assert_eq!(read("# AGENTS_FARM_TRACKER_WRITES=off"), None);
        let twice =
            "AGENTS_FARM_TRACKER_WRITES=on\nexport AGENTS_FARM_TRACKER_WRITES = \"off\" # now";
        assert_eq!(read(twice).as_deref(), Some("off"));
    }
}
