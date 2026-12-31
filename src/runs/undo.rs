//! Takes back what a run start did before it failed or before a factory restart cut it off.

use std::io::ErrorKind;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::time::{sleep, timeout};

use super::{git, is_worktree, remove_worktree, stage_in, worktree_of};
use crate::azure::Scope;
use crate::poll::{self, StartWrites, Tracker};
use crate::processes::kill_tree;
use crate::projects::{AppState, run_read_only};
use crate::stages::{Stage, quoted};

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
    /// `None` until `make_folder`. Any other folder at the worktree's path may hold work.
    pub folder: Option<Folder>,
}

impl Cut {
    fn made(&self, worktree: &Path) -> bool {
        let (Some(made), Some(now)) = (&self.folder, Folder::at(worktree)) else {
            return false;
        };
        // Earlier is the same folder too: macOS takes it back with an older modification time.
        now.inode == made.inode && now.created <= made.created
    }
}

/// Tells a folder from a later one at the same path, which can get the same inode.
#[derive(Serialize, Deserialize)]
pub(super) struct Folder {
    inode: u64,
    /// Not every file system has it.
    created: Option<SystemTime>,
}

impl Folder {
    fn at(path: &Path) -> Option<Self> {
        let folder = path.symlink_metadata().ok()?;
        Some(Folder {
            inode: folder.ino(),
            created: folder.created().ok(),
        })
    }
}

impl AppState {
    /// For git to fill. Made here, since git fills an empty folder that somebody else made as well.
    pub(super) fn make_folder(
        &self,
        run: i64,
        begun: &mut Begun,
        worktree: &Path,
    ) -> Result<(), String> {
        let parent = worktree.parent().unwrap_or(worktree);
        let made = std::fs::create_dir_all(parent).and_then(|()| std::fs::create_dir(worktree));
        made.map_err(|e| match e.kind() {
            ErrorKind::AlreadyExists => may_hold_work(worktree),
            _ => format!("could not make {}: {e}", worktree.display()),
        })?;
        if let Some(cut) = &mut begun.cut {
            cut.folder = Folder::at(worktree);
        }
        let stored = self.remember_start(run, Some(begun));
        stored.map_err(|e| format!("not saved: {e}"))
    }

    /// Stored before the start does it, since a write can go through without an answer.
    pub(super) fn remember_start(&self, run: i64, begun: Option<&Begun>) -> rusqlite::Result<()> {
        let begun = begun.map(|begun| json!(begun).to_string());
        let sql = "UPDATE runs SET begun = ?1 WHERE id = ?2";
        let db = self.db.lock().unwrap();
        db.execute(sql, params![begun, run]).map(drop)
    }
}

pub(super) fn may_hold_work(folder: &Path) -> String {
    let path = folder.display();
    format!(
        "{path} is not a git worktree of an earlier run, and it may hold work. Move or remove it before you start a run"
    )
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
    if let Some(cut) = &mut begun.cut {
        let made = cut.made(worktree);
        // Without a folder, git still has to drop its record.
        if made || !worktree.exists() {
            remove_worktree(state, &cut.clone_path, worktree).await;
        }
        if made {
            // Git leaves it empty when it refuses the cut.
            let _ = tokio::fs::remove_dir(worktree).await;
        }
        if let Some(branch) = cut.branch.take()
            && let Err(e) = git(&cut.clone_path, &["branch", "-D", &branch]).await
        {
            eprintln!("could not delete the new branch {branch}: {e}");
        }
        // The next try must not delete a branch that came since, but it needs to know the folder.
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
/// drops git's record of it. Both do that to a folder that a new start cut too.
pub(super) async fn end_leftover_git(state: &AppState, worktree: &Path) -> Result<(), Leftover> {
    // On a loaded machine `ps` alone can take longer than a short grace time.
    let limit = state.grace + Duration::from_secs(30);
    no_git_left_within(limit, worktree, &state.data_dir).await
}

async fn no_git_left_within(
    limit: Duration,
    worktree: &Path,
    data_dir: &Path,
) -> Result<(), Leftover> {
    let look = no_git_left(worktree, data_dir);
    timeout(limit, look).await.unwrap_or(Err(Leftover::Unknown))
}

/// Why a git can still change a worktree after the look for one.
#[derive(Debug, PartialEq)]
pub(super) enum Leftover {
    /// Nobody can tell whether one is alive, or it did not end in time.
    Unknown,
    /// One is alive that this factory did not start, so it is not this factory's to end.
    NotOurs,
}

pub(super) fn not_ours(worktree: &Path) -> String {
    let path = worktree.display();
    format!(
        "a git that this factory did not start is at work on the worktree {path}. If it is that of another factory, on a copy of the data folder, leave this work item to that one. If not, try again once it has ended"
    )
}

async fn no_git_left(worktree: &Path, data_dir: &Path) -> Result<(), Leftover> {
    loop {
        // Without UTF-8 `ps` escapes a path that is not plain ASCII. The time zone is that of `start_time`.
        let mut list = vec!["TZ=UTC", "LC_ALL=C.UTF-8", "ps", "-A", "-ww"];
        list.extend(["-o", "pid=", "-o", "lstart=", "-o", "ucomm=", "-o", "args="]);
        let Ok(table) = run_read_only("env", &list).await else {
            return Err(Leftover::Unknown);
        };
        if let Some(look) = end_git_in(&table, worktree, data_dir).await {
            return look;
        }
        sleep(Duration::from_millis(50)).await;
    }
}

/// `table` holds one process a line: its id, its start time, the file name of its program and its
/// command. `None` when the next table has to tell: after a kill, or without the open files of a git.
async fn end_git_in(table: &str, worktree: &Path, data_dir: &Path) -> Option<Result<(), Leftover>> {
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
    let in_it = gits.iter().find(|(.., command)| command.contains(&path));
    if let Some(&&(pid, started, ..)) = in_it {
        return end_if_ours(pid, started, data_dir).await;
    }
    if !gits.is_empty() {
        // One with the name alone is in another clone, or is in this one with a path that `ps` escaped.
        return Some(Err(Leftover::Unknown));
    }
    let mut none_left = Some(Ok(()));
    for &(pid, started, program, ref command) in &processes {
        if program != "git" || !command.ends_with(CHECKOUT) {
            continue;
        }
        let folder = open_file(pid, "cwd").await;
        if folder.is_none() {
            // It has most likely ended, which the next table tells.
            none_left = None;
        } else if folder == worktree.canonicalize().ok() {
            return end_if_ours(pid, started, data_dir).await;
        }
    }
    none_left
}

/// By its stdin, see `git_worktree`. A factory on a copy of the data folder has the same worktrees, but
/// its own data folder. The system names a folder that was moved since by its new place.
async fn end_if_ours(pid: u32, started: &str, data_dir: &Path) -> Option<Result<(), Leftover>> {
    if open_file(pid, "0").await? != data_dir {
        return Some(Err(Leftover::NotOurs));
    }
    kill_tree(pid, started).await;
    None
}

/// What a `git worktree add` starts to fill the worktree. It names no path, but it works in the worktree.
const CHECKOUT: &str = "git reset --hard --no-recurse-submodules ";

/// `file` is the number of an open file, or `cwd` for the folder that the process works in.
async fn open_file(pid: u32, file: &str) -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        let file = if file == "cwd" {
            file
        } else {
            &format!("fd/{file}")
        };
        return std::fs::read_link(format!("/proc/{pid}/{file}")).ok();
    }
    let pid = pid.to_string();
    // Without UTF-8 `lsof` escapes a path that is not plain ASCII.
    let lsof = ["LC_ALL=C.UTF-8", "/usr/sbin/lsof", "-a", "-d", file];
    let lsof = [&lsof[..], &["-Fn", "-p", &pid]].concat();
    let fields = run_read_only("env", &lsof).await.ok()?;
    let path = fields.lines().find_map(|line| line.strip_prefix('n'))?;
    Some(path.into())
}

/// What the dev has to do about a cut-off start that the host never takes back.
fn left_for_the_dev(cut: &Cut, written: &StartWrites, worktree: &Path, stage: Stage) -> String {
    let (clone, path) = (quoted(&cut.clone_path), quoted(&worktree.to_string_lossy()));
    let mut left: Vec<String> = vec![];
    if worktree.exists() && !cut.made(worktree) {
        left.push("First save what you need from the worktree, its commits too: that start may not have made it.".into());
    }
    left.push(if stage == Stage::Triage {
        "The worktree: the next triage of this work item replaces it.".into()
    } else {
        format!(
            "The worktree: run `git -C {clone} worktree remove --force --force {path}`. If git refuses, delete the folder and run it again."
        )
    });
    if let Some(branch) = &cut.branch {
        let name = quoted(branch);
        left.push(format!(
            "The branch `{branch}`: run `git -C {clone} branch -D {name}` after that."
        ));
    }
    if written.claimed {
        left.push("The claim on the tracker: unassign yourself.".into());
    }
    for tag in &written.untagged {
        left.push(format!("The tag `{tag}` on the tracker: add it again."));
    }
    if let Some((from, to)) = &written.moved {
        left.push(format!(
            "The state on the tracker: set it back to `{from}` if it is still `{to}`."
        ));
    }
    let left = left.join("\n- ");
    format!(
        "The cut-off start can have left what is listed here, and the host does not take it back later. If that git is not another factory's, do this once it has ended and before a new run of this work item starts:\n\n- {left}"
    )
}

/// For a waiting run whose start a restart cut off. The run's own tracker, since the project can have
/// another one by now. Returns the folder at the worktree's path when that start did not make it.
/// `is_last_try` is for a run that ends with the error.
pub(super) async fn take_back_cut_off(
    state: &AppState,
    run: i64,
    is_last_try: bool,
) -> Result<Option<PathBuf>, String> {
    let begun = "SELECT project_id, work_item, stage, tracker_url, begun FROM runs
         WHERE id = ?1 AND begun IS NOT NULL";
    type Row = (i64, i64, Stage, String, String);
    let begun: Vec<Row> = state.rows(begun, [run], |r| {
        let stage = stage_in(r, 2)?;
        Ok((r.get(0)?, r.get(1)?, stage, r.get(3)?, r.get(4)?))
    });
    let Some((project, number, stage, url, begun)) = begun.into_iter().next() else {
        return Ok(None);
    };
    let tracker = Tracker::at(&url, &Scope::default()).ok_or("unreadable tracker URL")?;
    let begun: Begun = serde_json::from_str(&begun).map_err(|e| e.to_string())?;
    // Where the start cut it, since the project can have another clone by now.
    let clone_path = begun.cut.as_ref().map_or("", |cut| &cut.clone_path);
    let worktree = worktree_of(state, clone_path, project, &tracker, number, stage);
    let mut not_made = None;
    if let Some(cut) = &begun.cut {
        let look = end_leftover_git(state, &worktree).await;
        if look == Err(Leftover::NotOurs) {
            let why = not_ours(&worktree);
            let mut error = format!("What the cut-off start left could not be taken back: {why}");
            if is_last_try {
                let left = left_for_the_dev(cut, &begun.written, &worktree, stage);
                error += &format!(".\n\n{left}");
            }
            return Err(error);
        }
        // Git forgets a worktree before it has deleted all of it, and then refuses what is left. One
        // that git still knows is left to git: without its `.git` file, git would keep the record for
        // good.
        if !cut.made(&worktree) {
            not_made = worktree.exists().then(|| worktree.clone());
        } else if look.is_ok()
            && !is_worktree(&worktree).await
            && let Err(e) = tokio::fs::remove_dir_all(&worktree).await
        {
            eprintln!("could not delete {}: {e}", worktree.display());
        }
    }
    let undone = take_back(state, run, &tracker, number, &worktree, begun).await;
    undone.map_err(|e| match &not_made {
        Some(folder) => format!("{e}\n\n{}", may_hold_work(folder)),
        None => e,
    })?;
    poll::reread(state, project, &tracker, number).await;
    Ok(not_made)
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Stdio;

    use tempfile::TempDir;
    use tokio::process::{Child, Command};

    use super::*;
    use crate::processes::start_time;
    use crate::projects::run_command;

    /// A folder with a space in its path, by the path that the system names it by.
    fn data_folder() -> (TempDir, PathBuf) {
        let data = tempfile::Builder::new().prefix("my data").tempdir();
        let data = data.unwrap();
        let path = data.path().canonicalize().unwrap();
        (data, path)
    }

    /// Of the factory on `data`, named as a `git worktree` with these arguments. It waits for good.
    fn git_worktree(data: &Path, args: &[&str]) -> Child {
        Command::new("sh")
            .arg0("git")
            .args(["-c", "while :; do sleep 1; done", "worktree"])
            .args(args)
            .stdin(File::open(data).unwrap())
            .process_group(0)
            .kill_on_drop(true)
            .spawn()
            .unwrap()
    }

    fn cuts(data: &Path, worktree: &Path) -> Child {
        let worktree = worktree.to_str().unwrap();
        git_worktree(data, &["add", "--detach", worktree, "HEAD"])
    }

    /// A real `git worktree add` below `folder`, with a space in the path of the program, the clone and
    /// the worktree. Its checkout waits until `folder` is gone. Also the id of what waits.
    async fn real_cut_in(folder: &Path, data: &Path) -> (Child, u32, PathBuf) {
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
            .stdin(File::open(data).unwrap())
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

    #[test]
    fn what_is_left_names_the_state_from_before_and_no_branch_that_the_start_did_not_make() {
        let mut cut = Cut {
            clone_path: "/clone".into(),
            branch: None,
            folder: None,
        };
        let written = StartWrites {
            moved: Some(("New".into(), "Committed".into())),
            ..StartWrites::default()
        };

        let left = left_for_the_dev(&cut, &written, Path::new("/clone/worktree"), Stage::Verify);

        let (_, left) = left.split_once("\n\n").unwrap();
        let remove = "git -C '/clone' worktree remove --force --force '/clone/worktree'";
        let state = "set it back to `New` if it is still `Committed`.";
        assert_eq!(
            left,
            format!(
                "- The worktree: run `{remove}`. If git refuses, delete the folder and run it again.\n- The state on the tracker: {state}"
            )
        );

        cut.branch = Some("o'brien/41".into());
        let left = left_for_the_dev(&cut, &written, Path::new("/clone/worktree"), Stage::Verify);
        assert!(left.contains(r"branch -D 'o'\''brien/41'`"), "{left}");
    }

    #[test]
    fn what_is_left_warns_of_a_folder_that_the_start_may_not_have_made() {
        let folder = tempfile::tempdir().unwrap();
        let mut cut = Cut {
            clone_path: "/clone".into(),
            branch: None,
            folder: None,
        };
        for stage in [Stage::Verify, Stage::Triage] {
            for made in [false, true] {
                cut.folder = made.then(|| Folder::at(folder.path()).unwrap());
                let left = left_for_the_dev(&cut, &StartWrites::default(), folder.path(), stage);
                let (_, left) = left.split_once("\n\n- ").unwrap();
                assert_eq!(left.starts_with("First save"), !made, "{left}");
            }
        }
    }

    #[tokio::test]
    async fn a_git_in_a_path_with_a_space_is_ended() {
        let folder = tempfile::tempdir().unwrap();
        let (_data, data) = data_folder();
        let (mut our_git, _, ours) = real_cut_in(folder.path(), &data).await;

        assert_eq!(no_git_left(&ours, &data).await, Ok(()));

        let ended = timeout(Duration::from_secs(5), our_git.wait()).await;
        assert_eq!(ended.expect("still alive").unwrap().signal(), Some(9));
    }

    #[tokio::test]
    async fn a_look_that_runs_out_of_time_cannot_tell_whether_a_git_is_alive() {
        let folder = tempfile::tempdir().unwrap();
        let ours = folder.path().join(folder.path().file_name().unwrap());
        let (_data, data) = data_folder();
        // A look ends one git, then waits 50 ms. So at least one of the five outlives four waits.
        let mut gits: Vec<_> = (0..5).map(|_| cuts(&data, &ours)).collect();

        let look = no_git_left_within(Duration::from_millis(200), &ours, &data).await;

        assert_eq!(look, Err(Leftover::Unknown));
        assert!(gits.iter_mut().any(|git| git.try_wait().unwrap().is_none()));
        assert_eq!(no_git_left(&ours, &data).await, Ok(()), "with more time");
    }

    #[tokio::test]
    async fn a_git_of_another_factory_on_the_same_worktree_stays_alive_and_so_does_its_checkout() {
        let folder = tempfile::tempdir().unwrap();
        let ((_data, data), (_copy, copy)) = (data_folder(), data_folder());
        let (mut their_git, their_checkout, worktree) = real_cut_in(folder.path(), &data).await;

        assert_eq!(no_git_left(&worktree, &copy).await, Err(Leftover::NotOurs));
        assert!(their_git.try_wait().unwrap().is_none());

        their_git.kill().await.unwrap();
        assert_eq!(no_git_left(&worktree, &copy).await, Err(Leftover::NotOurs));
        assert_ne!(start_time(their_checkout).await, "");

        let mut removes = git_worktree(&data, &["remove", worktree.to_str().unwrap()]);
        assert_eq!(no_git_left(&worktree, &copy).await, Err(Leftover::NotOurs));
        assert!(removes.try_wait().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_git_of_a_factory_whose_data_folder_moved_is_ended() {
        let folder = tempfile::tempdir().unwrap();
        let (_parent, parent) = data_folder();
        let (before, after) = (parent.join("before"), parent.join("after"));
        std::fs::create_dir(&before).unwrap();
        let ours = folder.path().join(folder.path().file_name().unwrap());
        let mut our_git = cuts(&before, &ours);
        std::fs::rename(&before, &after).unwrap();

        assert_eq!(no_git_left(&ours, &after).await, Ok(()));

        assert_eq!(our_git.wait().await.unwrap().signal(), Some(9));
    }

    #[tokio::test]
    async fn a_checkout_that_outlived_its_git_is_ended_and_that_of_another_clone_stays_alive() {
        let (our_folder, their_folder) =
            (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (_data, data) = data_folder();
        let (mut our_git, our_checkout, ours) = real_cut_in(our_folder.path(), &data).await;
        let (mut their_git, their_checkout, _) = real_cut_in(their_folder.path(), &data).await;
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

        assert_eq!(no_git_left(&ours, &data).await, Ok(()));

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
        let (_data, data) = data_folder();
        // As a cut and a teardown remove it.
        for remove in [
            &["remove", "--force", "--force"][..],
            &["remove", "--force"],
            &["remove"],
        ] {
            let removes = |path| git_worktree(&data, &[remove, &[path]].concat());
            let (mut our_git, mut longer_git) = (removes(ours_path), removes(&longer));

            assert_eq!(no_git_left(&ours, &data).await, Ok(()), "{remove:?}");

            assert_eq!(our_git.wait().await.unwrap().signal(), Some(9));
            assert!(longer_git.try_wait().unwrap().is_none());

            let mut their_git = removes(theirs.to_str().unwrap());
            let look = no_git_left(&ours, &data).await;
            assert_eq!(look, Err(Leftover::Unknown), "theirs can be ours to `ps`");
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
        let (_data, data) = data_folder();
        let (mut our_git, mut their_git) = (cuts(&data, &ours), cuts(&data, &theirs));

        let look = no_git_left(&ours, &data).await;
        assert_eq!(look, Err(Leftover::Unknown), "theirs can be ours to `ps`");

        assert_eq!(our_git.wait().await.unwrap().signal(), Some(9));
        assert!(their_git.try_wait().unwrap().is_none());

        their_git.kill().await.unwrap();
        assert_eq!(no_git_left(&ours, &data).await, Ok(()));
    }

    #[tokio::test]
    async fn a_process_that_got_the_id_of_a_listed_git_stays_alive() {
        let ours = Path::new("/clone/worktree");
        let (_data, data) = data_folder();
        let mut reused = cuts(&data, ours);
        let pid = reused.id().unwrap();
        let before = "Thu Jan  1 00:00:00 1970";
        let table = format!(
            "  {pid} {before}     git              git worktree add {} HEAD\n",
            ours.display()
        );

        assert_eq!(end_git_in(&table, ours, &data).await, None);

        let ended = timeout(Duration::from_millis(500), reused.wait()).await;
        assert!(ended.is_err(), "{ended:?}");
    }

    #[tokio::test]
    async fn a_checkout_in_an_unknown_folder_leaves_it_open_and_does_not_hide_our_git() {
        let ours = Path::new("/clone/worktree");
        let unknown = "  999999999 Thu Jan  1 00:00:00 1970     git              git reset --hard --no-recurse-submodules\n";
        let (_data, data) = data_folder();
        let mut our_git = cuts(&data, ours);
        let pid = our_git.id().unwrap();
        let started = start_time(pid).await;
        let table = format!(
            "{unknown}  {pid} {started}     git              git worktree add {} HEAD\n",
            ours.display()
        );

        assert_eq!(end_git_in(&table, ours, &data).await, None);

        let ended = timeout(Duration::from_secs(5), our_git.wait()).await;
        assert_eq!(ended.expect("still alive").unwrap().signal(), Some(9));
        assert_eq!(end_git_in(unknown, ours, &data).await, None);
    }

    #[tokio::test]
    async fn a_program_that_is_no_git_does_not_count_when_its_command_quotes_one() {
        let table = "  999999999 Thu Jan  1 00:00:00 1970     zsh              /bin/zsh -c /My Tools/git worktree add /clone/worktree HEAD\n";

        let look = end_git_in(table, Path::new("/clone/worktree"), Path::new("/data")).await;

        assert_eq!(look, Some(Ok(())));
    }
}
