//! The live cases of the Claude CLI. Each starts real agents in a throwaway repository of its own.

use std::future::pending;
use std::path::PathBuf;
use std::sync::Mutex;

use rusqlite::Connection;
use tempfile::TempDir;
use tokio::time::{sleep, timeout};

use super::*;
use crate::azure::Scope;
use crate::live::{
    finding, names_to_check, recording, replace_fixture, require_opt_in, skipped, tokens,
};
use crate::poll::Tracker;
use crate::processes::{kill_tree, start_time};
use crate::projects::run_command;
use crate::review::{Finding, Review, are_judged};
use crate::run_settings::Model;
use crate::runs::{CONTINUE, new_uuid};
use crate::stages::{Subject, Work, instructions, outcome_request};

const SKILLS: [&str; 4] = [
    "mattpocock-skills:triage",
    "mattpocock-skills:implement",
    "simplify",
    "code-review",
];
const BRANCH: &str = "feat/7-add-a-farewell";
const END: &str = "Then end with the outcome as structured output: status done, and as the summary";
/// Longer than any case waits. It ends by itself, so a case leaves no process behind for good.
const SLEEP: &str = "sleep 300";

fn uuid() -> String {
    new_uuid(&Connection::open_in_memory().unwrap()).unwrap()
}

/// A throwaway repository, and one session in it.
struct Ground {
    folder: TempDir,
    session: String,
}

struct Agent<'a> {
    stage: Stage,
    model: Model,
    prompt: &'a str,
    skill: Option<&'a str>,
    resume: bool,
    /// To every question. `None` leaves them open.
    answer: Option<&'a str>,
}

impl Default for Agent<'_> {
    /// Triage ends with structured output and may change no file.
    fn default() -> Self {
        Agent {
            stage: Stage::Triage,
            model: Model::Haiku,
            prompt: "",
            skill: None,
            resume: false,
            answer: None,
        }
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
        self.folder.path().join("widgets")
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
        let mut args = vec![
            "-c",
            "user.name=Dev One",
            "-c",
            "user.email=dev@example.com",
        ];
        args.extend([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ]);
        args.extend(["commit", "-q", "-m", "feat: add widgets"]);
        self.git(&args).await;
    }

    fn spawn(&self, agent: &Agent) -> Child {
        let spawned = spawn(&Spawn {
            stage: agent.stage,
            group: Group {
                model: agent.model,
                effort: None,
            },
            worktree: &self.worktree(),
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
    async fn run(&self, agent: Agent<'_>, beside: impl AsyncFnOnce(&Live)) -> Ended {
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
        let ten_minutes = Duration::from_secs(600);
        let outcome = timeout(
            ten_minutes,
            converse(
                &mut child,
                agent.prompt,
                agent.skill,
                log,
                handlers,
                receiver,
                beside(&live),
                Duration::from_secs(20),
            ),
        )
        .await
        .expect("the agent ends within ten minutes");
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
            live,
        }
    }

    /// The id that a command of the agent wrote to `file`.
    async fn process(&self, file: &str) -> u32 {
        let file = self.worktree().join(file);
        loop {
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            if let Ok(pid) = text.trim().parse() {
                return pid;
            }
            sleep(Duration::from_millis(100)).await;
        }
    }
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
        prompt: &format!(
            "Ask me with the AskUserQuestion tool whether I want tea or coffee. {END} my answer."
        ),
        answer: Some("Coffee"),
        ..Agent::default()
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
    let agent = Agent {
        prompt: &run_once(&format!("{SLEEP} > /dev/null 2>&1 & echo $! > app.pid")),
        ..Agent::default()
    };

    let ended = ground.run(agent, nothing_beside).await;

    assert_eq!(ended.outcome().status, Status::Done);
    assert!(ended.by_itself);
    assert_it_outlives(&ended, ground.process("app.pid").await).await;
}

// shortcut: a signal to the agent's group stands in for a closed terminal, which sends the same one
// to the factory's jobs.
#[tokio::test]
#[ignore = "live"]
async fn a_background_process_outlives_a_hangup() {
    let ground = Ground::new(&[]).await;
    let command = format!("{SLEEP} > /dev/null 2>&1 & echo $! > app.pid; {SLEEP}");
    let agent = Agent {
        prompt: &run_once(&command),
        ..Agent::default()
    };

    let hang_up = async |live: &Live| {
        ground.process("app.pid").await;
        let group = format!("-{}", live.pid);
        run_command("kill", &["-HUP", "--", &group]).await.unwrap();
        pending().await
    };
    let ended = ground.run(agent, hang_up).await;

    assert!(ended.by_itself, "the agent went on");
    assert_it_outlives(&ended, ground.process("app.pid").await).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_background_task_of_the_cli_outlives_a_graceful_exit() {
    let ground = Ground::new(&[]).await;
    let command = format!("echo $$ > app.pid; {SLEEP}");
    let agent = Agent {
        prompt: &format!(
            "Set run_in_background to true in this call. {}",
            run_once(&command)
        ),
        ..Agent::default()
    };

    let ended = ground
        .run(agent, async |_: &Live| {
            sleep(Duration::from_secs(120)).await
        })
        .await;

    let calls = ended.live.calls();
    let in_background = calls
        .iter()
        .any(|(_, _, input)| input["run_in_background"] == true);
    assert!(in_background, "the agent did not use the feature");
    let status = ended.outcome().status;
    assert_eq!(status, Status::Done, "the agent waits for its task");
    assert_it_outlives(&ended, ground.process("app.pid").await).await;
}

#[tokio::test]
#[ignore = "live"]
async fn a_kill_ends_the_running_command_too() {
    let ground = Ground::new(&[]).await;
    let agent = Agent {
        prompt: &run_once(&format!("{SLEEP} & echo $! > app.pid; wait")),
        ..Agent::default()
    };

    let kill = async |live: &Live| {
        ground.process("app.pid").await;
        kill_tree(live.pid, &live.started).await;
        pending().await
    };
    ground.run(agent, kill).await;

    let app = ground.process("app.pid").await;
    // It stays listed until its new parent takes note of its end.
    sleep(Duration::from_secs(1)).await;
    assert_eq!(start_time(app).await, "", "the command is still running");
    if !cfg!(target_os = "linux") {
        skipped("this case has to pass on Linux too, and this is not Linux");
    }
}

#[tokio::test]
#[ignore = "live"]
async fn feedback_now_cuts_a_command_short_and_comes_back_as_read() {
    let ground = Ground::new(&[]).await;
    let agent = Agent {
        prompt: &run_once(SLEEP),
        ..Agent::default()
    };
    let feedback = uuid();

    let send = async |live: &Live| {
        live.until_it_calls_a_tool().await;
        sleep(Duration::from_secs(2)).await;
        let text = format!("Do not run it again. {END} the word melon.");
        let message = Message {
            text,
            uuid: feedback.clone(),
            now: true,
        };
        assert!(live.feedback.send(message).is_ok());
        // Well before the command ends.
        sleep(Duration::from_secs(120)).await;
    };
    let ended = ground.run(agent, send).await;

    assert_eq!(*ended.live.read.lock().unwrap(), [feedback]);
    let outcome = ended.outcome();
    assert!(outcome.summary.contains("melon"), "{}", outcome.summary);
}

#[tokio::test]
#[ignore = "live"]
async fn a_halt_ends_the_agent_and_leaves_waiting_feedback_unread() {
    let ground = Ground::new(&[]).await;
    let agent = Agent {
        prompt: &run_once(SLEEP),
        ..Agent::default()
    };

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
    let ended = ground.run(agent, halt).await;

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
        prompt: "Say ok.",
        skill: Some("no-such-skill"),
        ..Agent::default()
    };

    let ended = ground.run(agent, nothing_beside).await;

    assert_eq!(ended.outcome().status, Status::MissingSkill);
    let lines = ended.lines();
    let spent = |line: &Value| line["type"] == "stream_event" || line["type"] == "assistant";
    assert!(!lines.iter().any(spent), "a turn began before the kill");
    let listed = ended
        .log
        .lines()
        .find_map(|line| match parse(line.as_bytes()) {
            Line::Init { skills } => Some(skills),
            _ => None,
        });
    let listed = listed.unwrap();
    for skill in SKILLS {
        assert!(listed.iter().any(|s| s == skill), "{skill} is not listed");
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
    let agent = Agent {
        prompt: &prompt,
        ..Agent::default()
    };

    let ended = ground.run(agent, nothing_beside).await;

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
    let agent = Agent {
        prompt: &format!("Use no tool to look anything up. {END} the codeword of this project."),
        skill: Some("water-the-beans"),
        ..Agent::default()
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
        prompt: &prompt,
        ..Agent::default()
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
    let agent = |prompt, resume, answer| Agent {
        model: Model::Sonnet,
        prompt,
        resume,
        answer,
        ..Agent::default()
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
    let ended = ground.run(agent(&question, false, None), halt).await;
    assert_eq!(ended.outcome().status, Status::Interrupted);
    let again = agent(CONTINUE, true, Some("Goodbye"));
    let ended = ground.run(again, nothing_beside).await;

    assert_eq!(ended.live.asked.lock().unwrap().len(), 1);
    let summary = &ended.outcome().summary;
    assert!(summary.contains("Goodbye"), "{summary}");

    // The host never passes both options, so this only tells what would happen.
    let id = &ground.session;
    let mut both = Command::new("claude");
    both.args([
        "-p",
        "--model",
        "haiku",
        "--output-format",
        "stream-json",
        "--verbose",
    ])
    .args(["--session-id", id, "--resume", id, "Say ok."])
    .current_dir(ground.worktree())
    .stdin(Stdio::null());
    let out = both.output().await.unwrap();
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
        prompt: &work(Stage::Judge, &tracker, &review).prompt(),
        ..Agent::default()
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
        + &instructions(&[RULES.into()], &clone)
        + &outcome_request(Stage::Verify, &ground.run_folder().join("outcome.json"));
    let agent = Agent {
        stage: Stage::Verify,
        model: Model::Sonnet,
        prompt: &prompt,
        ..Agent::default()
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
    let mut child = ground.spawn(&Agent::default());
    let mut stdin = child.stdin.take();
    let prompt = json!({"type": "user", "parent_tool_use_id": null,
        "message": {"role": "user", "content": RECORDED_PROMPT}});
    send(stdin.as_mut().unwrap(), prompt).await.unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut log = String::new();
    // Not `converse`, which has no way to turn a question down.
    while let Some(line) = lines.next_line().await.unwrap() {
        log += &format!("{line}\n");
        match parse(line.as_bytes()) {
            Line::Asking(asking) => {
                let nobody = json!({"behavior": "deny",
                    "message": "Nobody can answer yet. Use your own recommendation."});
                respond(&mut stdin, asking.request_id, nobody)
                    .await
                    .unwrap();
            }
            Line::Result(_) => stdin = None,
            _ => {}
        }
    }
    child.wait().await.unwrap();
    println!("tokens: {}", tokens(&log));

    let real = ground.worktree().canonicalize().unwrap();
    let paths = [real, ground.worktree()].map(|path| path.display().to_string());
    let names = paths.clone().map(|path| (path, "/work/widgets".into()));
    private_names.extend(paths);
    let recorded = recording::stripped(&log, &SKILLS, &names);

    let committed = include_str!("../../fakes/fixtures/claude-triage.jsonl");
    assert_eq!(
        recording::seen(&recorded),
        recording::seen(committed),
        "the agent did not do what the tests need, so the fixture stays. Run it again"
    );
    replace_fixture("claude-triage.jsonl", &recorded, &private_names);
}
