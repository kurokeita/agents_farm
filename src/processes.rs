use crate::projects::{run_command, run_read_only};

/// As `ps` words it, in UTC: the time zone can change before the next look. Empty when no such process
/// is there.
pub async fn start_time(pid: u32) -> String {
    let pid = pid.to_string();
    let ps = ["TZ=UTC", "LC_ALL=C", "ps", "-o", "lstart=", "-p", &pid];
    let started = run_read_only("env", &ps).await.unwrap_or_default();
    started.trim().to_string()
}

/// Kills the process group of `pid` and its live descendants: the Bash tool runs each command in a
/// group of its own. Another start time means a reused process id, which is left alone.
pub async fn kill_tree(pid: u32, started: &str) {
    if started.is_empty() || start_time(pid).await != started {
        return;
    }
    let table = run_read_only("ps", &["-A", "-o", "pid=", "-o", "ppid="]).await;
    let mut targets = vec![format!("-{pid}")];
    let tree = with_descendants(pid, &table.unwrap_or_default());
    targets.extend(tree.iter().map(u32::to_string));
    let mut args = vec!["-KILL", "--"];
    args.extend(targets.iter().map(String::as_str));
    // An error says that one of them was gone already. The others got the signal.
    let _ = run_command("kill", &args).await;
}

/// `table` holds one process a line: its id and its parent's.
fn with_descendants(pid: u32, table: &str) -> Vec<u32> {
    let processes: Vec<(u32, u32)> = table
        .lines()
        .filter_map(|line| {
            let mut ids = line.split_whitespace().map(str::parse);
            Some((ids.next()?.ok()?, ids.next()?.ok()?))
        })
        .collect();
    let mut found = vec![pid];
    let mut next = 0;
    while let Some(&parent) = found.get(next) {
        let children = processes.iter().filter(|(_, ppid)| *ppid == parent);
        found.extend(children.map(|(child, _)| child));
        next += 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descendants_are_found_at_any_depth_and_in_any_order() {
        let table = " 30 20\n 20 10\n 11 1\n 10 1\n 21 10\n 31 11\n";
        assert_eq!(with_descendants(10, table), [10, 20, 21, 30]);
    }

    #[tokio::test]
    async fn a_process_with_another_start_time_is_not_killed() {
        let mut child = tokio::process::Command::new("sleep")
            .arg("60")
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let pid = child.id().unwrap();
        let started = start_time(pid).await;

        kill_tree(pid, "Thu Jan  1 00:00:00 1970").await;
        kill_tree(pid, "").await;
        assert_eq!(start_time(pid).await, started);
        assert!(child.try_wait().unwrap().is_none());

        kill_tree(pid, &started).await;
        assert!(!child.wait().await.unwrap().success());
    }
}
