//! The setup script and the teardown script of a worktree. The host runs them itself, with no agent.

use std::fs::File;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio::time::{sleep, timeout};

use crate::agent::PORT_VARIABLE;
use crate::projects::{WorktreeEntry, run_command};
use crate::stream::{Outcome, Status};

const SHOWN_OUTPUT: usize = 4000;

/// The output goes to a file, not to a pipe: an app that the script leaves behind may hold it open.
pub fn spawn(
    script: &WorktreeEntry,
    worktree: &Path,
    port: Option<i64>,
    output: &Path,
) -> std::io::Result<Child> {
    let output = File::create(output)?;
    // The path goes in as `$0`, so the shell reads the arguments but never the path. With `exec`
    // the script itself gets the pause, not a shell around it.
    let command = format!("exec \"./$0\" {}", script.arguments);
    Command::new("sh")
        .args(["-c", &command, &script.name])
        .envs(port.map(|port| (PORT_VARIABLE, port.to_string())))
        .current_dir(worktree)
        .stdin(Stdio::null())
        .stdout(output.try_clone()?)
        .stderr(output)
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
}

/// When `halt` resolves, the script's process group gets a SIGTERM, and `grace` to end before what
/// is left of it is killed. A script that is itself still alive by then is left for the caller to
/// kill, with its descendants. `stage` names the script to the dev.
pub async fn wait(
    child: &mut Child,
    stage: &str,
    output: &Path,
    halt: impl Future<Output = ()>,
    grace: Duration,
) -> Result<Outcome, String> {
    let exit = tokio::select! {
        exit = child.wait() => exit.map_err(|e| format!("could not wait for the {stage} script: {e}"))?,
        () = halt => {
            if let Some(pid) = child.id() {
                let group = format!("-{pid}");
                let _ = run_command("kill", &["-TERM", "--", &group]).await;
                let all_gone = async {
                    let _ = child.wait().await;
                    while run_command("kill", &["-0", "--", &group]).await.is_ok() {
                        sleep(Duration::from_millis(50)).await;
                    }
                };
                // The group keeps its id for as long as it has a member, so this hits no other one.
                if timeout(grace, all_gone).await.is_err() && child.id().is_none() {
                    let _ = run_command("kill", &["-KILL", "--", &group]).await;
                }
            }
            return Ok(Outcome::interrupted());
        }
    };
    if exit.success() {
        let summary = format!("The {stage} script ended well.");
        return Ok(Outcome::new(Status::Done, summary));
    }
    let written = std::fs::read(output).unwrap_or_default();
    let end = &written[written.len().saturating_sub(SHOWN_OUTPUT)..];
    Err(format!(
        "The {stage} script failed with {exit}. The end of its output:\n\n```text\n{}\n```\n\nAll of it is in `{}`.",
        String::from_utf8_lossy(end).trim(),
        output.display()
    ))
}
