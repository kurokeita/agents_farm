//! The setup script of a worktree. The host runs it itself, with no agent.

use std::fs::File;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::time::timeout;

use crate::agent::PORT_VARIABLE;
use crate::processes::kill_tree;
use crate::projects::run_command;
use crate::stream::{Outcome, Status};

const SHOWN_OUTPUT: usize = 4000;

/// The output goes to a file, not to a pipe: an app that the script leaves behind may hold it open.
pub fn spawn(
    script: &str,
    worktree: &Path,
    port: Option<i64>,
    output: &Path,
) -> std::io::Result<Child> {
    let output = File::create(output)?;
    Command::new("sh")
        .args(["-c", script])
        .envs(port.map(|port| (PORT_VARIABLE, port.to_string())))
        .current_dir(worktree)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
}

/// When `halt` resolves, the script gets a SIGTERM and `grace` to end before it is killed.
pub async fn wait(
    child: &mut Child,
    started: &str,
    output: &Path,
    halt: impl Future<Output = ()>,
    grace: Duration,
) -> Result<Outcome, String> {
    let exit = tokio::select! {
        exit = child.wait() => exit.map_err(|e| format!("could not wait for the setup script: {e}"))?,
        () = halt => {
            if let Some(pid) = child.id() {
                let group = format!("-{pid}");
                let _ = run_command("kill", &["-TERM", "--", &group]).await;
                if timeout(grace, child.wait()).await.is_err() {
                    kill_tree(pid, started).await;
                    let _ = child.kill().await;
                }
            }
            return Ok(Outcome::interrupted());
        }
    };
    if exit.success() {
        return Ok(Outcome::new(Status::Done, "The setup script ended well."));
    }
    let written = std::fs::read(output).unwrap_or_default();
    let end = &written[written.len().saturating_sub(SHOWN_OUTPUT)..];
    Err(format!(
        "The setup script failed with {exit}. The end of its output:\n\n```text\n{}\n```\n\nAll of it is in `{}`.",
        String::from_utf8_lossy(end).trim(),
        output.display()
    ))
}
