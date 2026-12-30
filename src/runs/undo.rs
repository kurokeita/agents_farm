//! Takes back what a run start did before it failed or before a factory restart cut it off.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::{sleep, timeout};

use super::{git, is_worktree, remove_worktree, stage_in, worktree_of};
use crate::azure::Scope;
use crate::poll::{self, StartWrites, Tracker};
use crate::processes::kill_tree;
use crate::projects::{AppState, run_command};
use crate::stages::Stage;

/// What a run start did so far.
#[derive(Default, Serialize, Deserialize)]
pub(super) struct Begun {
    pub cut: Option<Cut>,
    pub written: StartWrites,
}

/// A worktree that the start cut.
#[derive(Serialize, Deserialize)]
pub(super) struct Cut {
    pub clone_path: String,
    /// Only a branch that the start made. Any other may hold work.
    pub branch: Option<String>,
}

impl AppState {
    /// Stored before the start does it, since a write can go through without an answer.
    pub(super) fn remember_start(&self, run: i64, begun: Option<&Begun>) -> rusqlite::Result<()> {
        let begun = begun.map(|begun| json!(begun).to_string());
        let sql = "UPDATE runs SET begun = ?1 WHERE id = ?2";
        let db = self.db.lock().unwrap();
        db.execute(sql, params![begun, run]).map(drop)
    }
}

/// An error is for the dev: the tracker still has what the start wrote.
pub(super) async fn take_back(
    state: &AppState,
    run: i64,
    tracker: &Tracker,
    number: i64,
    worktree: &Path,
    mut begun: Begun,
) -> Result<(), String> {
    let not_stored = |e| format!("not saved: {e}");
    if let Some(Cut { clone_path, branch }) = begun.cut.take() {
        remove_worktree(&clone_path, worktree).await;
        if let Some(branch) = branch
            && let Err(e) = git(&clone_path, &["branch", "-D", &branch]).await
        {
            eprintln!("could not delete the new branch {branch}: {e}");
        }
        // The next try must not delete a branch that came since.
        state
            .remember_start(run, Some(&begun))
            .map_err(not_stored)?;
    }
    let undone = tracker.undo_start(number, &begun.written).await;
    undone.map_err(|e| {
        format!("What the run start wrote to the tracker could not be taken back: {e}")
    })?;
    state.remember_start(run, None).map_err(not_stored)
}

/// The `git worktree add` of a factory that ended can live on, and so can its `git worktree remove`.
/// The first writes into the folder, and deletes it when it fails. The second deletes it, and then
/// drops git's record of it. Both do that to a folder that a new start cut too. `false` when nobody can
/// tell whether one is alive, or when it does not end in time.
pub(super) async fn end_leftover_git(state: &AppState, worktree: &Path) -> bool {
    // On a loaded machine `ps` alone can take longer than a short grace time.
    let limit = state.grace + Duration::from_secs(30);
    timeout(limit, no_git_left(worktree)).await == Ok(true)
}

async fn no_git_left(worktree: &Path) -> bool {
    loop {
        // Without UTF-8 `ps` escapes a path that is not plain ASCII. The time zone is that of `start_time`.
        let mut list = vec!["TZ=UTC", "LC_ALL=C.UTF-8", "ps", "-A", "-ww"];
        list.extend(["-o", "pid=", "-o", "lstart=", "-o", "ucomm=", "-o", "args="]);
        let Ok(table) = run_command("env", &list).await else {
            return false;
        };
        if let Some(none_left) = end_git_in(&table, worktree).await {
            return none_left;
        }
        sleep(Duration::from_millis(50)).await;
    }
}

/// `table` holds one process a line: its id, its start time, the file name of its program and its
/// command. `None` when the next table has to tell: after a kill, or without the folder of a checkout.
async fn end_git_in(table: &str, worktree: &Path) -> Option<bool> {
    let path = format!(" {} ", worktree.display());
    let name = worktree.file_name().unwrap_or_default().to_string_lossy();
    let name = format!("/{name} ");
    let has_the_name = |program: &str, command: &str| {
        let first_word = command.split(' ').next().unwrap_or_default();
        let mut either = [" worktree add ", " worktree remove "].iter();
        // The command alone does not tell where a program path with a space ends.
        (program == "git" || first_word.ends_with("git"))
            && either.any(|part| command.contains(part))
            && command.contains(&name)
    };
    let processes = table.lines().filter_map(|line| {
        let (pid, rest) = line.trim().split_once(' ')?;
        // As in `Thu Jan  1 00:00:00 1970`.
        let (started, rest) = rest.trim_start().split_at_checked(24)?;
        let (program, command) = rest.trim_start().split_once(' ')?;
        // With a space at the end, where a `git worktree remove` has the path.
        let command = format!("{} ", command.trim_start());
        Some((pid.parse().ok()?, started, program, command))
    });
    let processes: Vec<_> = processes.collect();
    let gits = processes.iter();
    let gits = gits.filter(|(_, _, program, command)| has_the_name(program, command));
    let gits: Vec<_> = gits.collect();
    let ours = gits.iter().find(|(.., command)| command.contains(&path));
    if let Some(&&(pid, started, ..)) = ours {
        kill_tree(pid, started).await;
        return None;
    }
    if !gits.is_empty() {
        // One with the name alone is in another clone, or is ours with a path that `ps` escaped.
        return Some(false);
    }
    let mut none_left = Some(true);
    for &(pid, started, program, ref command) in &processes {
        if program != "git" || !command.ends_with(CHECKOUT) {
            continue;
        }
        let folder = working_folder(pid).await;
        if folder.is_none() {
            // It has most likely ended, which the next table tells.
            none_left = None;
        } else if folder == worktree.canonicalize().ok() {
            kill_tree(pid, started).await;
            return None;
        }
    }
    none_left
}

/// What a `git worktree add` starts to fill the worktree. It names no path, but it works in the worktree.
const CHECKOUT: &str = "git reset --hard --no-recurse-submodules ";

async fn working_folder(pid: u32) -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        return std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
    }
    let pid = pid.to_string();
    // Without UTF-8 `lsof` escapes a path that is not plain ASCII.
    let lsof = ["LC_ALL=C.UTF-8", "/usr/sbin/lsof", "-a", "-d", "cwd"];
    let lsof = [&lsof[..], &["-Fn", "-p", &pid]].concat();
    let fields = run_command("env", &lsof).await.ok()?;
    let folder = fields.lines().find_map(|line| line.strip_prefix('n'))?;
    Some(folder.into())
}

/// For a waiting run whose start a restart cut off. The run's own tracker, since the project can have
/// another one by now.
pub(super) async fn take_back_cut_off(state: &AppState, run: i64) -> Result<(), String> {
    let begun = "SELECT project_id, work_item, stage, tracker_url, begun FROM runs
         WHERE id = ?1 AND begun IS NOT NULL";
    type Row = (i64, i64, Stage, String, String);
    let begun: Vec<Row> = state.rows(begun, [run], |r| {
        let stage = stage_in(r, 2)?;
        Ok((r.get(0)?, r.get(1)?, stage, r.get(3)?, r.get(4)?))
    });
    let Some((project, number, stage, url, begun)) = begun.into_iter().next() else {
        return Ok(());
    };
    let tracker = Tracker::at(&url, &Scope::default()).ok_or("unreadable tracker URL")?;
    let begun: Begun = serde_json::from_str(&begun).map_err(|e| e.to_string())?;
    // Where the start cut it, since the project can have another clone by now.
    let clone_path = begun.cut.as_ref().map_or("", |cut| &cut.clone_path);
    let worktree = worktree_of(state, clone_path, project, &tracker, number, stage);
    if begun.cut.is_some() {
        // Git forgets a worktree before it has deleted all of it, and then refuses what is left. No
        // folder was there when the start stored its cut, so this one holds no work. One that git
        // still knows is left to git: without its `.git` file, git would keep the record for good.
        if end_leftover_git(state, &worktree).await
            && worktree.exists()
            && !is_worktree(&worktree).await
            && let Err(e) = tokio::fs::remove_dir_all(&worktree).await
        {
            eprintln!("could not delete {}: {e}", worktree.display());
        }
    }
    take_back(state, run, &tracker, number, &worktree, begun).await?;
    poll::reread(state, project, &tracker, number).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;

    use tokio::process::{Child, Command};

    use super::*;
    use crate::processes::start_time;

    /// Named as a `git worktree` with these arguments, and waits for good.
    fn git_worktree(args: &[&str]) -> Child {
        Command::new("sh")
            .arg0("git")
            .args(["-c", "read _", "worktree"])
            .args(args)
            .stdin(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    }

    fn cuts(worktree: &Path) -> Child {
        git_worktree(&["add", "--detach", worktree.to_str().unwrap(), "HEAD"])
    }

    /// A real `git worktree add` below `folder`, with a space in the path of the program, the clone and
    /// the worktree. Its checkout waits until `folder` is gone. Also the id of what waits.
    async fn real_cut_in(folder: &Path) -> (Child, u32, PathBuf) {
        let clone = folder.join("my clone");
        let clone_path = clone.to_str().unwrap();
        let exec_path = run_command("git", &["--exec-path"]).await.unwrap();
        std::fs::create_dir_all(folder.join("My Tools")).unwrap();
        let program = folder.join("My Tools/git");
        std::os::unix::fs::symlink(Path::new(exec_path.trim()).join("git"), &program).unwrap();

        run_command("git", &["init", "-q", clone_path])
            .await
            .unwrap();
        std::fs::write(clone.join(".gitattributes"), "a.txt filter=waits\n").unwrap();
        std::fs::write(clone.join("a.txt"), "a\n").unwrap();
        git(clone_path, &["add", "."]).await.unwrap();
        let author = ["-c", "user.name=a", "-c", "user.email=a@example.com"];
        let commit = [&author[..], &["commit", "-qm", "a"]].concat();
        git(clone_path, &commit).await.unwrap();
        let waiting = folder.join("waiting");
        let file = waiting.display();
        let waits = format!("echo $$ > '{file}'; while [ -e '{file}' ]; do sleep 0.1; done");
        git(clone_path, &["config", "filter.waits.smudge", &waits])
            .await
            .unwrap();

        // Its own name, since `ps` also lists the gits of the other tests.
        let name = folder.file_name().unwrap().to_str().unwrap();
        let worktree = clone.join(format!("my {name}"));
        let cut = Command::new(program)
            .args(["-C", clone_path, "worktree", "add", "--detach"])
            .arg(&worktree)
            .arg("HEAD")
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let waits = async {
            loop {
                let id = std::fs::read_to_string(&waiting).unwrap_or_default();
                if let Ok(id) = id.trim().parse() {
                    return id;
                }
                sleep(Duration::from_millis(20)).await;
            }
        };
        let id = timeout(Duration::from_secs(30), waits).await.unwrap();
        (cut, id, worktree)
    }

    #[tokio::test]
    async fn a_git_in_a_path_with_a_space_is_ended() {
        let folder = tempfile::tempdir().unwrap();
        let (mut our_git, _, ours) = real_cut_in(folder.path()).await;

        assert!(no_git_left(&ours).await);

        let ended = timeout(Duration::from_secs(5), our_git.wait()).await;
        assert_eq!(ended.expect("still alive").unwrap().signal(), Some(9));
    }

    #[tokio::test]
    async fn a_checkout_that_outlived_its_git_is_ended_and_that_of_another_clone_stays_alive() {
        let (our_folder, their_folder) =
            (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (mut our_git, our_checkout, ours) = real_cut_in(our_folder.path()).await;
        let (mut their_git, their_checkout, _) = real_cut_in(their_folder.path()).await;
        our_git.kill().await.unwrap();
        their_git.kill().await.unwrap();
        assert_ne!(start_time(our_checkout).await, "");
        let mut other_git = Command::new("git")
            .args(["cat-file", "--batch"])
            .current_dir(&ours)
            .stdin(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();

        assert!(no_git_left(&ours).await);

        assert!(other_git.try_wait().unwrap().is_none());
        let ended = async {
            while !start_time(our_checkout).await.is_empty() {
                sleep(Duration::from_millis(20)).await;
            }
        };
        let ended = timeout(Duration::from_secs(5), ended).await;
        assert!(ended.is_ok(), "still alive");
        assert_ne!(start_time(their_checkout).await, "");
    }

    #[tokio::test]
    async fn a_git_that_removes_the_worktree_is_ended_and_that_of_another_one_stays_alive() {
        let folder = tempfile::tempdir().unwrap();
        // Its own name, since `ps` also lists the gits of another run of this test.
        let name = folder.path().file_name().unwrap();
        let ours = folder.path().join("my clone").join(name);
        let ours_path = ours.to_str().unwrap();
        let theirs = folder.path().join("other").join(name);
        // As work item 17 beside work item 1.
        let longer = format!("{ours_path}7");
        // As a cut and a teardown remove it.
        for remove in [
            &["remove", "--force", "--force"][..],
            &["remove", "--force"],
            &["remove"],
        ] {
            let removes = |path| git_worktree(&[remove, &[path]].concat());
            let (mut our_git, mut longer_git) = (removes(ours_path), removes(&longer));

            assert!(no_git_left(&ours).await, "{remove:?}");

            assert_eq!(our_git.wait().await.unwrap().signal(), Some(9));
            assert!(longer_git.try_wait().unwrap().is_none());

            let mut their_git = removes(theirs.to_str().unwrap());
            assert!(!no_git_left(&ours).await, "theirs can be ours to `ps`");
            assert!(their_git.try_wait().unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn a_git_that_cuts_the_same_folder_name_in_another_clone_stays_alive() {
        let folder = tempfile::tempdir().unwrap();
        // Its own name, since `ps` also lists the gits of another run of this test.
        let name = folder.path().file_name().unwrap();
        let ours = folder.path().join("my cloné").join(name);
        let theirs = folder.path().join("other").join(name);
        let (mut our_git, mut their_git) = (cuts(&ours), cuts(&theirs));

        assert!(!no_git_left(&ours).await, "theirs can be ours to `ps`");

        assert_eq!(our_git.wait().await.unwrap().signal(), Some(9));
        assert!(their_git.try_wait().unwrap().is_none());

        their_git.kill().await.unwrap();
        assert!(no_git_left(&ours).await);
    }

    #[tokio::test]
    async fn a_process_that_got_the_id_of_a_listed_git_stays_alive() {
        let ours = Path::new("/clone/worktree");
        let mut reused = cuts(ours);
        // It ends once this closes, as `wait` does.
        let _stdin = reused.stdin.take();
        let pid = reused.id().unwrap();
        let before = "Thu Jan  1 00:00:00 1970";
        let table = format!(
            "  {pid} {before}     git              git worktree add {} HEAD\n",
            ours.display()
        );

        assert_eq!(end_git_in(&table, ours).await, None);

        let ended = timeout(Duration::from_millis(500), reused.wait()).await;
        assert!(ended.is_err(), "{ended:?}");
    }

    #[tokio::test]
    async fn a_checkout_in_an_unknown_folder_leaves_it_open_and_does_not_hide_our_git() {
        let ours = Path::new("/clone/worktree");
        let unknown = "  999999999 Thu Jan  1 00:00:00 1970     git              git reset --hard --no-recurse-submodules\n";
        let mut our_git = cuts(ours);
        let pid = our_git.id().unwrap();
        let started = start_time(pid).await;
        let table = format!(
            "{unknown}  {pid} {started}     git              git worktree add {} HEAD\n",
            ours.display()
        );

        assert_eq!(end_git_in(&table, ours).await, None);

        let ended = timeout(Duration::from_secs(5), our_git.wait()).await;
        assert_eq!(ended.expect("still alive").unwrap().signal(), Some(9));
        assert_eq!(end_git_in(unknown, ours).await, None);
    }

    #[tokio::test]
    async fn a_program_that_is_no_git_does_not_count_when_its_command_quotes_one() {
        let table = "  999999999 Thu Jan  1 00:00:00 1970     zsh              /bin/zsh -c /My Tools/git worktree add /clone/worktree HEAD\n";

        let none_left = end_git_in(table, Path::new("/clone/worktree")).await;

        assert_eq!(none_left, Some(true));
    }
}
