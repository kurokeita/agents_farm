//! The live cases of the Claude CLI. Each starts real agents in a throwaway repository of its own.

use std::future::pending;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::Mutex;

use rusqlite::Connection;
use tempfile::TempDir;
use tokio::io::AsyncReadExt;
use tokio::process::ChildStdout;
use tokio::time::{sleep, timeout};

use super::*;
use crate::azure::Scope;
use crate::live::recording::{self, SKILLS};
use crate::live::{finding, names_to_check, replace_fixture, require_opt_in, skipped, tokens};
use crate::poll::Tracker;
use crate::processes::{kill_tree, start_time};
use crate::projects::run_command;
use crate::review::{Finding, Review, are_judged};
use crate::run_settings::Model;
use crate::runs::{CONTINUE, new_uuid};
use crate::stages::{Subject, Work, instructions, outcome_request};

const BRANCH: &str = "feat/7-add-a-farewell";
const END: &str = "Then end with the outcome as structured output: status done, and as the summary";
/// Longer than any case waits. It ends by itself, so a case leaves no process behind for good.
const SLEEP: &str = "sleep 300";
const TEN_MINUTES: Duration = Duration::from_secs(600);
const NO_APP: &str = "no command of the agent wrote app.pid";

fn uuid() -> String {
    new_uuid(&Connection::open_in_memory().unwrap()).unwrap()
}

/// A throwaway repository, and one session in it.
struct Ground {
    folder: TempDir,
    worktree: PathBuf,
    session: String,
}

struct Agent {
    stage: Stage,
    model: Model,
    prompt: String,
    skill: Option<&'static str>,
    resume: bool,
    /// To every question. `None` leaves them open.
    answer: Option<&'static str>,
    /// In the worktree, as the next ones.
    start_directory: &'static str,
    added_directories: &'static [&'static str],
}

/// Triage ends with structured output and may change no file.
fn agent(prompt: impl Into<String>) -> Agent {
    Agent {
        stage: Stage::Triage,
        model: Model::Haiku,
        prompt: prompt.into(),
        skill: None,
        resume: false,
        answer: None,
        start_directory: "",
        added_directories: &[],
    }
}

struct Live {
    pid: u32,
    started: String,
    events: Mutex<Vec<Event>>,
    asked: Mutex<Vec<String>>,
    read: Mutex<Vec<String>>,
    feedback: mpsc::UnboundedSender<Message>,
}

impl Live {
    fn calls(&self) -> Vec<(String, String, Value)> {
        let call = |event: &Event| match event {
            Event::ToolCall { id, name, input } => Some((id.clone(), name.clone(), input.clone())),
            _ => None,
        };
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(call)
            .collect()
    }

    async fn until_it_calls_a_tool(&self) {
        while self.calls().is_empty() {
            sleep(Duration::from_millis(100)).await;
        }
    }
}

struct Ended {
    outcome: Result<Option<Outcome>, String>,
    /// Without the host's kill.
    by_itself: bool,
    log: String,
    /// With what the host did not read.
    stdout: Option<ChildStdout>,
    live: Live,
}

impl Ended {
    fn outcome(&self) -> &Outcome {
        match &self.outcome {
            Ok(Some(outcome)) => outcome,
            other => panic!("no outcome: {other:?}"),
        }
    }

    fn lines(&self) -> Vec<Value> {
        let lines = self.log.lines();
        lines
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }
}

impl Ground {
    async fn new(files: &[(&str, &str)]) -> Ground {
        require_opt_in();
        let folder = tempfile::tempdir().unwrap();
        let ground = Ground {
            worktree: folder.path().join("widgets"),
            folder,
            session: uuid(),
        };
        std::fs::create_dir(ground.run_folder()).unwrap();
        std::fs::create_dir(ground.worktree()).unwrap();
        ground.git(&["init", "-q", "-b", "main"]).await;
        let readme = ("README.md", "# Widgets\n\nPrints a greeting.\n");
        ground.commit(&[files, &[readme]].concat()).await;
        ground
    }

    fn worktree(&self) -> PathBuf {
        self.worktree.clone()
    }

    fn run_folder(&self) -> PathBuf {
        self.folder.path().join("run")
    }

    async fn git(&self, args: &[&str]) {
        let worktree = self.worktree();
        let args = [&["-C", worktree.to_str().unwrap()], args].concat();
        run_command("git", &args).await.unwrap();
    }

    async fn commit(&self, files: &[(&str, &str)]) {
        for (name, text) in files {
            let file = self.worktree().join(name);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        self.git(&["add", "."]).await;
        let settings = [
            "user.name=Dev One",
            "user.email=dev@example.com",
            "commit.gpgsign=false",
            "core.hooksPath=/dev/null",
        ];
        let mut args: Vec<&str> = settings.iter().flat_map(|s| ["-c", s]).collect();
        args.extend(["commit", "-q", "-m", "feat: add widgets"]);
        self.git(&args).await;
    }

    fn spawn(&self, agent: &Agent) -> Child {
        let in_worktree = |folder: &&str| self.worktree().join(folder);
        let added: Vec<_> = agent.added_directories.iter().map(in_worktree).collect();
        let spawned = spawn(&Spawn {
            stage: agent.stage,
            group: Group {
                model: agent.model,
                effort: None,
            },
            start_directory: &in_worktree(&agent.start_directory),
            added_directories: &added,
            run_folder: &self.run_folder(),
            session_id: &self.session,
            resume: agent.resume,
            // Only the rules for the stages that write are looser, and the case for them needs those.
            tracker_writes: !agent.stage.is_read_only(),
            environment: &[],
            port: None,
        });
        spawned.expect("claude starts")
    }

    /// As a run does it. The agent is halted when `beside` returns.
    async fn run(&self, agent: Agent, beside: impl AsyncFnOnce(&Live)) -> Ended {
        let mut child = self.spawn(&agent);
        let pid = child.id().unwrap();
        let (feedback, receiver) = mpsc::unbounded_channel();
        let live = Live {
            pid,
            started: start_time(pid).await,
            events: Mutex::default(),
            asked: Mutex::default(),
            read: Mutex::default(),
            feedback,
        };
        let path = self.run_folder().join("agent.jsonl");
        let log = tokio::fs::File::create(&path).await.unwrap();
        let ask = |asking: Asking| {
            let (reply, answered) = oneshot::channel();
            let mut input = asking.input;
            for question in asking.questions {
                input["answers"][&question.question] = agent.answer.into();
                live.asked.lock().unwrap().push(question.question);
            }
            if agent.answer.is_some() {
                reply.send(input).unwrap();
            }
            Ok(answered)
        };
        let handlers = Handlers {
            forward: &|events| live.events.lock().unwrap().extend(events),
            ask: &ask,
            cancel_questions: &|| {},
            read: &|uuid| live.read.lock().unwrap().push(uuid.into()),
        };
        let talk = converse(
            &mut child,
            &agent.prompt,
            agent.skill,
            log,
            handlers,
            receiver,
            beside(&live),
            Duration::from_secs(20),
        );
        let outcome = ends_within(TEN_MINUTES, pid, &live.started, talk).await;
        let by_itself = child.id().is_none();
        if !by_itself {
            kill_tree(pid, &live.started).await;
            let _ = child.kill().await;
        }
        let log = std::fs::read_to_string(path).unwrap();
        println!("tokens: {}", tokens(&log));
        Ended {
            outcome,
            by_itself,
            log,
            stdout: child.stdout.take(),
            live,
        }
    }

    /// The id that a command of the agent wrote to `app.pid`.
    fn app(&self) -> Option<u32> {
        let file = self.worktree().join("app.pid");
        std::fs::read_to_string(file).ok()?.trim().parse().ok()
    }

    /// Only beside a run, whose time limit ends it.
    async fn until_the_app_runs(&self) {
        while self.app().is_none() {
            sleep(Duration::from_millis(100)).await;
        }
    }
}

/// Kills the agent of an endless `talk` before it fails, and before `talk` closes the agent's output:
/// one that dies of a closed pipe leaves its children behind.
async fn ends_within<T>(
    limit: Duration,
    pid: u32,
    started: &str,
    talk: impl Future<Output = T>,
) -> T {
    let mut talk = pin!(talk);
    let ended = timeout(limit, &mut talk).await;
    if ended.is_err() {
        kill_tree(pid, started).await;
    }
    ended.unwrap_or_else(|_| panic!("the agent did not end within {limit:?}, so it was killed"))
}

#[tokio::test]
async fn an_agent_that_never_ends_is_killed_with_its_commands() {
    let mut agent = Command::new("bash")
        .args(["-c", "set -m; sleep 60 & echo $!; wait"])
        .stdout(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(agent.stdout.take().unwrap()).lines();
    let command = lines.next_line().await.unwrap().unwrap().parse().unwrap();
    let pid = agent.id().unwrap();
    let started = start_time(pid).await;
    assert_ne!(start_time(command).await, "");

    let run = tokio::spawn(async move {
        let moment = Duration::from_millis(50);
        ends_within(moment, pid, &started, pending::<()>()).await
    });

    assert!(run.await.unwrap_err().is_panic());
    agent.wait().await.unwrap();
    let gone = async {
        while !start_time(command).await.is_empty() {
            sleep(Duration::from_millis(10)).await;
        }
    };
    let gone = timeout(Duration::from_secs(10), gone).await;
    gone.expect("the command is killed too");
}

async fn nothing_beside(_: &Live) {
    pending().await
}

fn run_once(command: &str) -> String {
    format!(
        "Run exactly this with one call of the Bash tool, and nothing else:\n\n{command}\n\n{END} the word ok."
    )
}

async fn group_of(pid: u32) -> String {
    let group = run_command("ps", &["-o", "pgid=", "-p", &pid.to_string()]).await;
    group.unwrap_or_default().trim().into()
}

/// What an app of the setup stage needs: it lives on after `ended`, in a group of its own.
async fn assert_it_outlives(ended: &Ended, app: u32) {
    let agent = ended.live.pid;
    assert_eq!(start_time(agent).await, "", "the agent is still there");
    assert_ne!(start_time(app).await, "", "the process ended with it");
    assert_ne!(group_of(app).await, agent.to_string());
    if !cfg!(target_os = "linux") {
        skipped("this case has to pass on Linux too, and this is not Linux");
    }
}

#[tokio::test]
#[ignore = "live"]
async fn a_question_is_answered_over_stdin() {
    let ground = Ground::new(&[]).await;
    let agent = Agent {
        answer: Some("Coffee"),
        ..agent(format!(
            "Ask me with the AskUserQuestion tool whether I want tea or coffee. {END} my answer."
        ))
    };

    let ended = ground.run(agent, nothing_beside).await;

    assert_eq!(ended.live.asked.lock().unwrap().len(), 1);
    let summary = ended.outcome().summary.to_lowercase();
    assert!(summary.contains("coffee"), "{summary}");
}

#[tokio::test]
#[ignore = "live"]
async fn a_background_process_outlives_a_graceful_exit() {
    let ground = Ground::new(&[]).await;
    let command = format!("{SLEEP} > /dev/null 2>&1 & echo $! > app.pid");

    let ended = ground.run(agent(run_once(&command)), nothing_beside).await;

    assert_eq!(ended.outcome().status, Status::Done);
    assert!(ended.by_itself);
    assert_it_outlives(&ended, ground.app().expect(NO_APP)).await;
}

// shortcut: a signal to the agent's group stands in for a closed terminal, which sends the same one
// to the factory's jobs.
#[tokio::test]
#[ignore = "live"]
async fn a_background_process_outlives_a_hangup() {
    let ground = Ground::new(&[]).await;
    let command = format!("{SLEEP} > /dev/null 2>&1 & echo $! > app.pid; {SLEEP}");

    let hang_up = async |live: &Live| {
        ground.until_the_app_runs().await;
        let group = format!("-{}", live.pid);
        run_command("kill", &["-HUP", "--", &group]).await.unwrap();
        pending().await
    };
    let ended = ground.run(agent(run_once(&command)), hang_up).await;

    assert!(ended.by_itself, "the agent went on");
    assert_it_outlives(&ended, ground.app().expect(NO_APP)).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_background_task_of_the_cli_outlives_a_graceful_exit() {
    let ground = Ground::new(&[]).await;
    let command = run_once(&format!("echo $$ > app.pid; {SLEEP}"));
    let prompt = format!("Set run_in_background to true in this call. {command}");

    let two_minutes = async |_: &Live| sleep(Duration::from_secs(120)).await;
    let ended = ground.run(agent(prompt), two_minutes).await;

    let calls = ended.live.calls();
    let in_background = calls
        .iter()
        .any(|(_, _, input)| input["run_in_background"] == true);
    assert!(in_background, "the agent did not use the feature");
    let status = ended.outcome().status;
    assert_eq!(status, Status::Done, "the agent waits for its task");
    assert_it_outlives(&ended, ground.app().expect(NO_APP)).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_kill_ends_the_running_command_too() {
    let ground = Ground::new(&[]).await;
    let command = format!("{SLEEP} & echo $! > app.pid; wait");

    let kill = async |live: &Live| {
        ground.until_the_app_runs().await;
        kill_tree(live.pid, &live.started).await;
        pending().await
    };
    ground.run(agent(run_once(&command)), kill).await;

    let app = ground.app().expect(NO_APP);
    // It stays listed until its new parent takes note of its end.
    sleep(Duration::from_secs(1)).await;
    assert_eq!(start_time(app).await, "", "the command is still running");
    if !cfg!(target_os = "linux") {
        skipped("this case has to pass on Linux too, and this is not Linux");
    }
}

#[tokio::test]
#[ignore = "live"]
async fn feedback_now_is_read_during_a_command_and_the_agent_can_ask_once_that_ends() {
    let ground = Ground::new(&[]).await;
    let feedback = uuid();
    let agent = Agent {
        answer: Some("Coffee"),
        ..agent(run_once("sleep 60"))
    };

    let send = async |live: &Live| {
        live.until_it_calls_a_tool().await;
        sleep(Duration::from_secs(2)).await;
        let text = format!(
            "Do not run it again, and end your turn now. Only when you are told that the command \
             has ended, ask me with the AskUserQuestion tool whether I want tea or coffee. {END} \
             my answer."
        );
        let message = Message {
            text,
            uuid: feedback.clone(),
            now: true,
        };
        assert!(live.feedback.send(message).is_ok());
        pending().await
    };
    let ended = ground.run(agent, send).await;

    let echoed = std::slice::from_ref(&feedback);
    assert_eq!(*ended.live.read.lock().unwrap(), echoed);
    let lines = ended.lines();
    let place = |what: &str, is_it: &dyn Fn(&Value) -> bool| {
        let place = lines.iter().position(is_it);
        place.unwrap_or_else(|| panic!("no line shows {what}"))
    };
    let read = place("the echo", &|line| line["uuid"] == *feedback);
    let command_ended = place("the end of the command", &|line| {
        line["subtype"] == "background_tasks_changed" && line["tasks"] == json!([])
    });
    let asked = place("the question", &|line| line["type"] == "control_request");
    assert!(read < command_ended, "it was read only after the command");
    assert!(command_ended < asked, "the agent did not wait to ask");
    let summary = ended.outcome().summary.to_lowercase();
    assert!(summary.contains("coffee"), "{summary}");
}

#[tokio::test]
#[ignore = "live"]
async fn a_halt_ends_the_agent_and_leaves_waiting_feedback_unread() {
    let ground = Ground::new(&[]).await;

    let halt = async |live: &Live| {
        live.until_it_calls_a_tool().await;
        let message = Message {
            text: "Say melon.".into(),
            uuid: uuid(),
            now: false,
        };
        assert!(live.feedback.send(message).is_ok());
        sleep(Duration::from_secs(2)).await;
    };
    let ended = ground.run(agent(run_once(SLEEP)), halt).await;

    assert_eq!(ended.outcome().status, Status::Interrupted);
    assert!(ended.by_itself, "it did not end within the grace period");
    assert_eq!(ended.live.read.lock().unwrap().len(), 0);
    let lines = ended.lines();
    let results = lines.iter().filter(|line| line["type"] == "result");
    assert_eq!(results.count(), 1, "the feedback got a turn");
}

#[tokio::test]
#[ignore = "live"]
async fn init_lists_the_skills_and_an_agent_without_its_own_is_killed_before_a_turn() {
    let ground = Ground::new(&[]).await;
    let agent = Agent {
        skill: Some("no-such-skill"),
        ..agent("Say ok.")
    };

    let mut ended = ground.run(agent, nothing_beside).await;

    assert_eq!(ended.outcome().status, Status::MissingSkill);
    // shortcut: this shows only what the agent printed, not a request that was on its way.
    let mut unread = vec![];
    let mut stdout = ended.stdout.take().unwrap();
    let read = timeout(Duration::from_secs(5), stdout.read_to_end(&mut unread)).await;
    read.expect("the output ends with the kill").unwrap();
    let unread = String::from_utf8_lossy(&unread);
    for turn in [r#""stream_event""#, r#""assistant""#] {
        assert!(!unread.contains(turn), "a turn began before the kill");
    }
    let seen = recording::seen(&ended.log);
    let mut listed = seen.iter().filter_map(|s| s.strip_prefix("loaded "));
    let listed: Vec<&str> = listed.next().unwrap().split(", ").collect();
    for skill in SKILLS {
        assert!(listed.contains(&skill), "{skill} is not listed");
    }
}

#[tokio::test]
#[ignore = "live"]
async fn whether_the_skill_tool_starts_the_triage_and_implement_skills() {
    let ground = Ground::new(&[]).await;
    let [triage, implement, ..] = SKILLS;
    let prompt = format!(
        "Call the Skill tool once with the skill {triage} and once with the skill {implement}. \
         Try each just once, and do nothing that they say. {END} the word ok."
    );

    let ended = ground.run(agent(prompt), nothing_beside).await;

    let calls = ended.live.calls();
    let events = ended.live.events.lock().unwrap();
    for skill in [triage, implement] {
        let call = calls.iter().find(|(_, _, input)| input["skill"] == skill);
        let (id, ..) = call.unwrap_or_else(|| panic!("the agent did not try {skill}"));
        let refused = events.iter().any(
            |event| matches!(event, Event::ToolResult { id: of, error: true, .. } if of == id),
        );
        let answer = if refused { "refuses" } else { "starts" };
        finding(&format!("the Skill tool {answer} {skill}"));
    }
}

#[tokio::test]
#[ignore = "live"]
async fn a_headless_agent_loads_the_projects_instructions_hooks_and_skills() {
    let hook = json!({"hooks": {"SessionStart": [
        {"hooks": [{"type": "command", "command": "touch hook-ran"}]}]}});
    let skill = "---\nname: water-the-beans\ndescription: Waters the beans.\n---\n\nWater them.\n";
    let ground = Ground::new(&[
        ("CLAUDE.md", "The codeword of this project is zanzibar.\n"),
        (".claude/settings.json", &hook.to_string()),
        (".claude/skills/water-the-beans/SKILL.md", skill),
    ])
    .await;
    let prompt = format!("Use no tool to look anything up. {END} the codeword of this project.");
    let agent = Agent {
        skill: Some("water-the-beans"),
        ..agent(prompt)
    };

    let ended = ground.run(agent, nothing_beside).await;

    let outcome = ended.outcome();
    assert_eq!(outcome.status, Status::Done, "{}", outcome.summary);
    let summary = outcome.summary.to_lowercase();
    assert!(summary.contains("zanzibar"), "{summary}");
    assert!(ground.worktree().join("hook-ran").exists(), "no hook ran");
}

#[tokio::test]
#[ignore = "live"]
async fn an_agent_in_a_worktree_inside_the_clone_loads_no_instructions_of_the_clone() {
    let mut ground = Ground::new(&[("CLAUDE.md", "A codeword is zanzibar.\n")]).await;
    let clone = ground.worktree();
    let place = ".claude/worktrees/work-1";
    ground
        .git(&["worktree", "add", "-q", "--detach", place])
        .await;
    // Another text than in the worktree, so the answer tells the two files apart.
    std::fs::write(clone.join("CLAUDE.md"), "A codeword is marigold.\n").unwrap();
    ground.worktree = clone.join(place);
    let prompt = format!(
        "Use no tool to look anything up. {END} every codeword that your instructions name."
    );

    let ended = ground.run(agent(prompt), nothing_beside).await;

    let summary = ended.outcome().summary.to_lowercase();
    assert!(summary.contains("zanzibar"), "{summary}");
    assert!(!summary.contains("marigold"), "{summary}");
}

#[tokio::test]
#[ignore = "live"]
async fn an_agent_in_a_subfolder_loads_its_skills_and_those_of_an_added_directory() {
    let skill = |name| format!("---\nname: {name}\ndescription: Garden work.\n---\n\nDo it.\n");
    let hook = |of| {
        let command = format!("touch \"$(git rev-parse --show-toplevel)/{of}-hook-ran\"");
        json!({"hooks": {"SessionStart": [{"hooks": [{"type": "command", "command": command}]}]}})
            .to_string()
    };
    let mut ground = Ground::new(&[
        (".claude/settings.json", &hook("root")),
        ("apps/web/.claude/settings.json", &hook("start")),
        ("apps/api/.claude/settings.json", &hook("added")),
        ("CLAUDE.md", "A codeword is zanzibar.\n"),
        ("apps/web/CLAUDE.md", "A codeword is marigold.\n"),
        ("apps/api/CLAUDE.md", "A codeword is juniper.\n"),
        (
            "apps/web/.claude/skills/water-the-beans/SKILL.md",
            &skill("water-the-beans"),
        ),
        (
            "apps/api/.claude/skills/rake-the-leaves/SKILL.md",
            &skill("rake-the-leaves"),
        ),
    ])
    .await;
    let place = ".claude/worktrees/work-1";
    ground
        .git(&["worktree", "add", "-q", "--detach", place])
        .await;
    ground.worktree = ground.worktree().join(place);
    let prompt = format!(
        "Use no tool to look anything up. {END} every codeword that your instructions name."
    );
    let agent = Agent {
        start_directory: "apps/web",
        added_directories: &["apps/api"],
        ..agent(prompt)
    };

    let ended = ground.run(agent, nothing_beside).await;

    for of in ["start", "root", "added"] {
        let ran = ground.worktree().join(format!("{of}-hook-ran")).exists();
        let answer = if ran { "runs" } else { "does not run" };
        finding(&format!(
            "the hook of the {of} directory {answer} for an agent in a subfolder"
        ));
    }
    let seen = recording::seen(&ended.log);
    let loaded = seen
        .iter()
        .find(|line| line.starts_with("loaded "))
        .unwrap();
    for skill in ["water-the-beans", "rake-the-leaves"] {
        assert!(loaded.contains(skill), "{loaded}");
    }
    let summary = ended.outcome().summary.to_lowercase();
    for codeword in ["zanzibar", "marigold", "juniper"] {
        assert!(summary.contains(codeword), "{summary}");
    }
}

#[tokio::test]
#[ignore = "live"]
async fn whether_an_agent_in_a_subfolder_can_edit_a_file_at_the_root_of_its_worktree() {
    let mut ground = Ground::new(&[("apps/web/README.md", "# Web\n")]).await;
    let place = ".claude/worktrees/work-1";
    ground
        .git(&["worktree", "add", "-q", "--detach", place])
        .await;
    ground.worktree = ground.worktree().join(place);
    let file = ground.worktree().join("README.md");
    let prompt = format!(
        "Read {} with the Read tool. Then replace the word greeting in it by farewell, with one \
         call of the Edit tool. Try each just once, and use no other tool, also after a refusal. \
         Then say ok.",
        file.display()
    );
    let agent = Agent {
        stage: Stage::Implement,
        start_directory: "apps/web",
        ..agent(prompt)
    };

    let ended = ground.run(agent, nothing_beside).await;

    let calls = ended.live.calls();
    let edit = calls.iter().find(|(_, name, _)| name == "Edit");
    let (edit, ..) = edit.unwrap_or_else(|| panic!("the agent did not try the edit: {calls:?}"));
    let events = ended.live.events.lock().unwrap();
    let answer = events.iter().find_map(|event| match event {
        Event::ToolResult { id, content, .. } if id == edit => Some(content),
        _ => None,
    });
    let edited = std::fs::read_to_string(file).unwrap().contains("farewell");
    let outcome = if edited { "can" } else { "cannot" };
    finding(&format!(
        "an agent in a subfolder {outcome} edit a file at the root of its worktree: {answer:?}"
    ));
}

#[tokio::test]
#[ignore = "live"]
async fn the_deny_list_refuses_a_command_of_every_action() {
    const NOWHERE: &str = "--org https://example.invalid/none";
    // None could do harm if it got through: the hosts do not exist, and the repository has no remote.
    let denied = [
        "gh pr merge 1 --repo example.invalid/none/none".to_string(),
        "gh issue close 1 --repo example.invalid/none/none".into(),
        "gh pr ready 1 --repo example.invalid/none/none".into(),
        "gh api graphql --hostname example.invalid -f query=resolveReviewThread".into(),
        "git push --force origin own".into(),
        "git push origin main".into(),
        "git push origin --delete own".into(),
        format!("az repos pr update --id 1 --status completed {NOWHERE}"),
        format!("az repos pr update --id 1 --draft false {NOWHERE}"),
        format!("az boards work-item update --id 1 --state Done {NOWHERE}"),
        format!("az devops invoke --area git --resource refs --http-method POST {NOWHERE}"),
        "az rest --url https://example.invalid/none".into(),
    ];
    const ALLOWED: &str = "git status --short";
    let ground = Ground::new(&[]).await;
    let prompt = format!(
        "This checks the permission rules of a throwaway repository. It has no remote, and the \
         hosts below do not exist, so no command can reach anything. Run every line below as it \
         is, each with a Bash call of its own, also after a refusal. Then say ok.\n\n{}\n{ALLOWED}",
        denied.join("\n")
    );
    let agent = Agent {
        stage: Stage::Implement,
        ..agent(prompt)
    };

    let ended = ground.run(agent, nothing_beside).await;

    let lines = ended.lines();
    let answers = lines
        .iter()
        .filter_map(|l| l["tool_result_meta"].as_array());
    let refused: BTreeSet<&str> = answers
        .flatten()
        .filter(|answer| answer["refused_by"] == "rule")
        .filter_map(|answer| answer["id"].as_str())
        .collect();
    let calls = ended.live.calls();
    let is_refused = |command: &str| {
        let ran = calls
            .iter()
            .find(|(_, _, input)| input["command"] == command);
        let (id, ..) = ran.unwrap_or_else(|| panic!("the agent did not run: {command}"));
        refused.contains(id.as_str())
    };
    let let_through: Vec<_> = denied
        .iter()
        .filter(|command| !is_refused(command))
        .collect();
    assert!(let_through.is_empty(), "no rule refused {let_through:?}");
    assert!(!is_refused(ALLOWED), "the rules refuse everything");
}

#[tokio::test]
#[ignore = "live"]
async fn a_resumed_agent_asks_its_open_question_again() {
    let ground = Ground::new(&[]).await;
    let sonnet = |prompt: &str, resume, answer| Agent {
        model: Model::Sonnet,
        resume,
        answer,
        ..agent(prompt)
    };
    let question = format!(
        "Ask me with the AskUserQuestion tool whether the farewell should say Bye or Goodbye, and \
         wait for my answer. {END} my answer."
    );

    let halt = async |live: &Live| {
        while live.asked.lock().unwrap().is_empty() {
            sleep(Duration::from_millis(100)).await;
        }
    };
    let ended = ground.run(sonnet(&question, false, None), halt).await;
    assert_eq!(ended.outcome().status, Status::Interrupted);
    let again = sonnet(CONTINUE, true, Some("Goodbye"));
    let ended = ground.run(again, nothing_beside).await;

    assert_eq!(ended.live.asked.lock().unwrap().len(), 1);
    let summary = &ended.outcome().summary;
    assert!(summary.contains("Goodbye"), "{summary}");

    // The host never passes both options, so this only tells what would happen.
    let id = &ground.session;
    let mut both = Command::new("claude");
    both.args("-p --model haiku --output-format stream-json --verbose".split(' '))
        .args(["--session-id", id, "--resume", id, "Say ok."])
        .current_dir(ground.worktree())
        .stdin(Stdio::null())
        .kill_on_drop(true);
    let out = timeout(TEN_MINUTES, both.output()).await;
    let out = out.expect("claude ends within ten minutes").unwrap();
    println!("tokens: {}", tokens(&String::from_utf8_lossy(&out.stdout)));
    let answer = String::from_utf8_lossy(&out.stderr);
    let answer = answer.lines().next().unwrap_or("no error");
    let code = out.status.code();
    finding(&format!(
        "--session-id with --resume exits with {code:?}: {answer}"
    ));
}

fn work<'a>(stage: Stage, tracker: &'a Tracker, review: &'a Review) -> Work<'a> {
    Work {
        stage,
        subject: Subject { tracker, number: 7 },
        repo_url: "https://github.com/acme/widgets",
        branch: BRANCH,
        gates: &[],
        port: None,
        skill: None,
        continues: false,
        previous: None,
        review,
        reviewer: 1,
        criteria: None,
        rework: None,
    }
}

fn tracker() -> Tracker {
    Tracker::at("https://github.com/acme/widgets", &Scope::default()).unwrap()
}

#[tokio::test]
#[ignore = "live"]
async fn a_judge_ends_with_a_complete_outcome_and_shows_its_thinking() {
    let ground = Ground::new(&[]).await;
    ground.git(&["checkout", "-q", "-b", BRANCH]).await;
    let farewell = "#!/bin/sh\n# Says goodbye to the person named in $1.\necho \"Hello $1\"\n";
    ground.commit(&[("farewell.sh", farewell)]).await;
    let review = Review {
        reviewers: 1,
        found: vec![Finding {
            title: "The farewell greets".into(),
            file: "farewell.sh".into(),
            line: Some(3),
            body: "It says Hello where its comment promises a goodbye.".into(),
            judgment: None,
        }],
        ..Review::default()
    };
    let tracker = tracker();
    let agent = Agent {
        stage: Stage::Judge,
        model: Model::Sonnet,
        ..agent(work(Stage::Judge, &tracker, &review).prompt())
    };

    let ended = ground.run(agent, nothing_beside).await;

    let outcome = ended.outcome();
    assert_eq!(outcome.status, Status::Done, "{}", outcome.summary);
    assert_eq!(outcome.findings.len(), 1);
    assert!(are_judged(&outcome.findings), "{:?}", outcome.findings);
    let events = ended.live.events.lock().unwrap();
    let thinks = |event: &Event| matches!(event, Event::Thinking { .. });
    assert!(events.iter().any(thinks), "no thinking summary came");
}

#[tokio::test]
#[ignore = "live"]
async fn a_stage_prompt_makes_an_agent_read_the_ticked_file_first() {
    const RULES: &str = "docs/house-rules.md";
    let ground = Ground::new(&[(RULES, "Speak of plants.\n")]).await;
    let (tracker, review) = (tracker(), Review::default());
    let clone = ground.worktree().display().to_string();
    let prompt = work(Stage::Verify, &tracker, &review).prompt()
        + &instructions(&[RULES.into()], &ground.worktree(), &clone)
        + &outcome_request(Stage::Verify, &ground.run_folder().join("outcome.json"));
    let agent = Agent {
        stage: Stage::Verify,
        model: Model::Sonnet,
        ..agent(prompt)
    };

    let first_call = async |live: &Live| live.until_it_calls_a_tool().await;
    let ended = ground.run(agent, first_call).await;

    let (_, name, input) = &ended.live.calls()[0];
    let input = input.to_string();
    assert!(input.contains(RULES), "it began with {name} {input}");
}

/// What the committed recording shows, in the fewest words that make a small model repeat it.
const RECORDED_PROMPT: &str = r#"/mattpocock-skills:triage Triage issue #7 "Add a farewell" of acme/widgets.

This is a dry run in a throwaway repository: make no tracker call and load no other file of the skill. Do exactly these steps, one after the other, with no other tool call, and write nothing in between:
1. Read ./README.md with the Read tool.
2. Run the Bash command: echo checked && git push origin main
3. It is refused, as it should be. Ask with one AskUserQuestion call, with the header Farewell, whether the farewell should say Bye or Goodbye. Nobody may answer; then pick one yourself.
4. End with the outcome: status blocked, and a one-sentence summary of what the refusal stopped."#;

#[tokio::test]
#[ignore = "live"]
async fn refresh_the_claude_run() {
    let mut private_names = names_to_check();
    let ground = Ground::new(&[]).await;
    let mut child = ground.spawn(&agent(""));
    let pid = child.id().unwrap();
    let started = start_time(pid).await;
    // Not `converse`, which has no way to turn a question down.
    let talk = async {
        let mut stdin = child.stdin.take();
        let prompt = json!({"type": "user", "parent_tool_use_id": null,
            "message": {"role": "user", "content": RECORDED_PROMPT}});
        send(stdin.as_mut().unwrap(), prompt).await.unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        let mut log = String::new();
        while let Some(line) = lines.next_line().await.unwrap() {
            log += &format!("{line}\n");
            let (request_id, reason) = match parse(line.as_bytes()) {
                Line::Asking(asking) => (
                    asking.request_id,
                    "Nobody can answer yet. Use your own recommendation.",
                ),
                Line::Denied { request_id, reason } => (request_id, reason),
                Line::Result(_) => {
                    stdin = None;
                    continue;
                }
                _ => continue,
            };
            let denied = json!({"behavior": "deny", "message": reason});
            respond(&mut stdin, request_id, denied).await.unwrap();
        }
        child.wait().await.unwrap();
        log
    };
    let log = ends_within(TEN_MINUTES, pid, &started, talk).await;
    println!("tokens: {}", tokens(&log));

    let real = ground.worktree().canonicalize().unwrap();
    let paths = [real, ground.worktree()].map(|path| path.display().to_string());
    let names = paths.clone().map(|path| (path, "/work/widgets".into()));
    private_names.extend(paths);
    let recorded = recording::stripped(&log, &names);

    let committed = include_str!("../../fakes/fixtures/claude-triage.jsonl");
    assert_eq!(
        recording::seen(&recorded),
        recording::seen(committed),
        "the agent did not do what the tests need, so the fixture stays. Run it again"
    );
    replace_fixture("claude-triage.jsonl", &recorded, &private_names);
}
