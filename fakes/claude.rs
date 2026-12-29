//! Fake `claude`. Reads the same scenario file as the fake `gh`:
//!   {"claude": {"replay": "/path/to/recording.jsonl", "result": {}, "until": "/path/to/file", "exit": 0}}
//! After the first stdin line it replays the recording. A control request in it waits for the
//! host's answer, but a result right after it goes out first. `false` for "asks" leaves the control
//! requests out. "result" overrides fields of the last line, and `null` for "result" leaves that
//! line out. "until" holds the last line back until that file exists. "delay" waits that many
//! milliseconds after each line. It exits only once the host closes stdin, as the real CLI does.
//! An interrupt ends the turn with an error result and exits 1, as the real CLI does. "children"
//! starts two processes that outlive it: one in its process group, and one in a group of its own, as
//! a Bash tool call has. "app" leaves one in the background, as a finished Bash tool call does: its
//! shell is gone, so it is a child of process 1. "stuck" ignores the interrupt and a closed stdin.
//! "run" is a shell command that runs in the agent's folder just before the last line. "outcome" is
//! written to the outcome file that the prompt names. "stages" holds the same fields by stage name,
//! and those of the stage that the prompt names win; a resumed agent's prompt names none. "review-2"
//! in "stages" is for the second reviewer alone and wins over "review".
//! Feedback is echoed when it is read, as CLI 2.1.357 does: after an answer or just before the last
//! line, so in the same turn. With "late" the turn ends first, and the feedback gets a turn of its
//! own, whose result has the fields of "late", and with `null` that turn never ends. An interrupt
//! without `cancel_queued` starts a turn for unread feedback too. Priority now is read at once. It
//! cancels an open question, which ends that turn with an empty result. "background" holds the fields
//! of one more result, which comes after the host closed stdin, as after a command that went on in
//! the background. "commands" is a list of names. Each priority now moves the next command to the
//! background, and the command ends once a file of its name exists beside the scenario. The agent
//! then gets a turn with stdin still open, whose result has the fields of "background". It first asks
//! "ask", a control request. "server" is a process of the agent's own that never ends. Its timeout
//! moved it to the background.
//! Every call, child, stdin line and feedback lands in calls.jsonl beside the scenario.
//! Compiled, as the fake `gh` is: a test run starts it 1,700 times.

#[path = "replay.rs"]
#[expect(
    dead_code,
    reason = "the rest of it is for the fakes that answer one call"
)]
mod replay;

use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio, exit};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

struct Agent {
    file: PathBuf,
    scenario: Map<String, Value>,
    begun: bool,
    asking: bool,
    stdin_ended: bool,
    unread: Vec<Value>,
    moved: Vec<String>,
    tasks: Vec<String>,
    last: Option<Value>,
}

static AGENT: OnceLock<Mutex<Agent>> = OnceLock::new();

fn agent() -> MutexGuard<'static, Agent> {
    AGENT.get().unwrap().lock().unwrap()
}

fn put(line: &str) {
    // A host that was killed reads nothing, so a failed write is no error.
    let _ = writeln!(std::io::stdout(), "{line}");
}

fn write(message: &Value) {
    put(&message.to_string());
}

fn merged(base: &Value, over: Option<&Value>) -> Value {
    let mut all = base.as_object().cloned().unwrap_or_default();
    if let Some(Value::Object(over)) = over {
        all.extend(over.clone());
    }
    Value::Object(all)
}

fn is_set(value: Option<&Value>) -> bool {
    !matches!(value, None | Some(Value::Null | Value::Bool(false)))
}

fn hang() {
    std::thread::sleep(Duration::from_secs(60));
}

impl Agent {
    fn get(&self, key: &str) -> Option<&Value> {
        self.scenario.get(key)
    }

    fn record(&self, call: &Value) {
        replay::record(&self.file, call);
    }

    fn read_feedback(&mut self) {
        for message in self.unread.drain(..) {
            write(&merged(&message, Some(&json!({"isReplay": true}))));
        }
    }

    fn list_tasks(&self) {
        let task = |id: &String| json!({"task_id": id, "task_type": "local_bash"});
        let tasks: Vec<Value> = self.tasks.iter().map(task).collect();
        write(&json!({"type": "system", "subtype": "background_tasks_changed", "tasks": tasks}));
    }

    fn move_to_background(&mut self, task_id: &str) {
        self.tasks.push(task_id.into());
        self.list_tasks();
        let patch = json!({"is_backgrounded": true});
        write(
            &json!({"type": "system", "subtype": "task_updated", "task_id": task_id, "patch": patch}),
        );
    }
}

/// What every stdin line does the moment it arrives, whatever the replay waits for.
fn on_line(line: &str) -> Value {
    let message: Value = serde_json::from_str(line).unwrap_or_else(|_| exit(1));
    let mut agent = agent();
    if message["type"] == "user" && agent.begun {
        agent.record(&json!({"feedback": message}));
        agent.unread.push(message.clone());
        if message["priority"] == "now" && !agent.asking {
            let next = agent.get("commands").map(|all| &all[agent.moved.len()]);
            if let Some(command) = next.and_then(Value::as_str).map(String::from) {
                agent.moved.push(command.clone());
                agent.move_to_background(&command);
            }
            agent.read_feedback();
        }
    }
    agent.begun = true;
    if message["request"]["subtype"] != "interrupt" {
        return message;
    }
    agent.record(&json!({"interrupt": message}));
    if is_set(agent.get("stuck")) {
        return message;
    }
    write(&json!({"type": "result", "subtype": "error_during_execution", "is_error": true}));
    if !agent.unread.is_empty() && !is_set(message["request"].get("cancel_queued")) {
        agent.read_feedback();
        let last = agent.last.clone().unwrap_or_else(|| exit(1));
        write(&merged(&last, agent.get("result")));
    }
    exit(1)
}

fn next_line(stdin: &Receiver<Value>) -> Value {
    loop {
        let Ok(message) = stdin.recv() else { exit(98) };
        let agent = agent();
        if agent.asking && message["type"] == "user" {
            let waits = agent.unread.iter().any(|m| m["uuid"] == message["uuid"]);
            if waits && message["priority"] == "now" {
                return message;
            }
            continue;
        }
        agent.record(&json!({"stdin": message}));
        return message;
    }
}

/// `asked` is the lock from before the question went out, so no line is read as not asked yet.
fn answer_to(stdin: &Receiver<Value>, request: &Value, asked: Option<MutexGuard<'static, Agent>>) {
    let mut asked = asked.unwrap_or_else(agent);
    asked.asking = true;
    drop(asked);
    let answer = next_line(stdin);
    let stuck = {
        let mut agent = agent();
        agent.asking = false;
        is_set(agent.get("stuck"))
    };
    if stuck && !answer["request"].is_null() {
        hang();
    }
    if answer["priority"] == "now" {
        write(&json!({"type": "control_cancel_request", "request_id": request["request_id"]}));
        write(&json!({"type": "result", "subtype": "success", "result": ""}));
    } else if answer["response"]["request_id"] != request["request_id"] {
        exit(97);
    }
    agent().read_feedback();
}

fn until(file: &Path, while_waiting: Option<&dyn Fn()>) {
    while !file.exists() {
        if agent().stdin_ended {
            exit(98);
        }
        if let Some(turn) = while_waiting {
            turn();
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The word between `before` and `after`, where `is_part` holds for each of its characters.
fn named<'a>(
    text: &'a str,
    before: &str,
    after: &str,
    is_part: fn(char) -> bool,
) -> Option<&'a str> {
    text.match_indices(before).find_map(|(at, _)| {
        let rest = &text[at + before.len()..];
        let end = rest.find(|c| !is_part(c)).unwrap_or(rest.len());
        (end > 0 && rest[end..].starts_with(after)).then(|| &rest[..end])
    })
}

fn main() {
    let file = replay::scenario();
    let read = |file: &PathBuf| -> Option<Map<String, Value>> {
        let text = std::fs::read_to_string(file).expect("read the scenario");
        let mut all: Value = serde_json::from_str(&text).expect("parse the scenario");
        all["claude"].as_object_mut().map(std::mem::take)
    };
    let scenario = file.as_ref().and_then(read);
    let (Some(file), Some(scenario)) = (file, scenario) else {
        eprintln!("fake claude: no scenario");
        exit(99);
    };
    let dir = file.parent().unwrap().to_path_buf();
    let env = |name: &str| std::env::var(name).ok();
    let agent_is = Agent {
        file,
        scenario,
        begun: false,
        asking: false,
        stdin_ended: false,
        unread: Vec::new(),
        moved: Vec::new(),
        tasks: Vec::new(),
        last: None,
    };
    agent_is.record(&json!({
        "claude": std::env::args().skip(1).collect::<Vec<_>>(),
        "cwd": std::env::current_dir().unwrap(),
        "nested": env("CLAUDECODE"),
        "port": env("WORKTREE_PORT"),
        "loadsAdded": env("CLAUDE_CODE_ADDITIONAL_DIRECTORIES_CLAUDE_MD"),
        "pid": std::process::id(),
    }));
    let _ = AGENT.set(Mutex::new(agent_is));

    let (lines_in, stdin) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let _ = lines_in.send(on_line(&line));
        }
        agent().stdin_ended = true;
    });

    let first = next_line(&stdin);
    let prompt = match &first["message"]["content"] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let not_space = |c: char| !c.is_whitespace();
    let stage = named(
        &prompt,
        "You are the ",
        " agent of a factory run",
        not_space,
    );
    let reviewer = named(&prompt, "You are reviewer ", " of", |c| c.is_ascii_digit());
    {
        let mut agent = agent();
        let stages = agent.get("stages").cloned().unwrap_or_default();
        let of_reviewer = format!(
            "{}-{}",
            stage.unwrap_or_default(),
            reviewer.unwrap_or_default()
        );
        for name in [stage.unwrap_or_default(), &of_reviewer] {
            if let Some(fields) = stages[name].as_object() {
                agent.scenario.extend(fields.clone());
            }
        }
    }
    let field = |key: &str| agent().get(key).cloned();
    let text = |key: &str| field(key).and_then(|v| v.as_str().map(String::from));
    let is_on = |key: &str| is_set(field(key).as_ref());

    if is_on("app") {
        let command = "sleep 60 >/dev/null 2>&1 & echo $!";
        let mut shell = Command::new("sh");
        shell.args(["-c", command]).process_group(0);
        shell.stdin(Stdio::null()).stderr(Stdio::null());
        let out = shell.output().expect("start the app");
        for line in String::from_utf8_lossy(&out.stdout).lines() {
            agent().record(&json!({"app": line.parse::<i64>().ok()}));
        }
    }
    if is_on("children") {
        for detached in [false, true] {
            let mut sleep = Command::new("sleep");
            sleep.arg("60").stdin(Stdio::null());
            sleep.stdout(Stdio::null()).stderr(Stdio::null());
            if detached {
                sleep.process_group(0);
            }
            #[expect(clippy::zombie_processes, reason = "it is there to outlive the fake")]
            let child = sleep.spawn().expect("start a child");
            agent().record(&json!({"child": child.id()}));
        }
    }
    if is_on("server") {
        agent().move_to_background("server");
    }
    let replay =
        std::fs::read_to_string(text("replay").expect("a replay")).expect("read the replay");
    let mut lines: VecDeque<&str> = replay.trim().split('\n').collect();
    let parse = |line: &str| -> Value { serde_json::from_str(line).expect("parse the replay") };
    let last_line = lines.pop_back().unwrap();
    let last: Value = serde_json::from_str(last_line).unwrap_or_default();
    agent().last = Some(last.clone());
    let delay = field("delay").and_then(|d| d.as_u64()).unwrap_or(0);
    let asks_are_off = field("asks") == Some(Value::Bool(false));
    while let Some(line) = lines.pop_front() {
        let message = parse(line);
        let asks = message["type"] == "control_request";
        if asks && asks_are_off {
            continue;
        }
        let asked = (asks && delay == 0).then(agent);
        put(line);
        std::thread::sleep(Duration::from_millis(delay));
        if !asks {
            continue;
        }
        if lines
            .front()
            .is_some_and(|next| parse(next)["type"] == "result")
        {
            put(lines.pop_front().unwrap());
        }
        answer_to(&stdin, &message, asked);
    }
    if is_on("stuck") {
        hang();
    }
    if let Some(file) = text("until") {
        until(Path::new(&file), None);
    }
    let (run, outcome, over, late) = (
        text("run"),
        field("outcome"),
        field("result"),
        field("late"),
    );
    let code = field("exit").and_then(|code| code.as_i64()).unwrap_or(0) as i32;
    // The fake in node read no stdin line while the command ran, so the result came before the
    // answer to an interrupt from that time. The tests of a pause at a stage's end count on it.
    let mut no_line_is_read = agent();
    if let Some(run) = run {
        let mut shell = Command::new("sh");
        shell
            .args(["-c", &run])
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        if !shell.status().expect("start the run").success() {
            exit(1);
        }
    }
    let report = named(&prompt, "Its path is `", "`", |c| c != '`');
    if let (Some(report), Some(outcome)) = (report, outcome.filter(|o| is_set(Some(o)))) {
        std::fs::write(report, outcome.to_string()).expect("write the outcome");
    }
    if over == Some(Value::Null) {
        exit(code);
    }
    {
        let result = merged(&last, over.as_ref());
        if late.is_none() {
            no_line_is_read.read_feedback();
        }
        // Left as it came when nothing overrides it: a recording can hold half an emoji.
        match over {
            Some(_) => write(&result),
            None => put(last_line),
        }
        drop(no_line_is_read);
        let feedback_turn = || {
            let mut agent = agent();
            if agent.unread.is_empty() {
                return;
            }
            agent.read_feedback();
            drop(agent);
            if late == Some(Value::Null) {
                hang();
            }
            write(&merged(&result, late.as_ref()));
        };
        feedback_turn();
        let after_command = merged(&result, field("background").as_ref());
        let mut done = 0;
        while let Some(command) = { agent().moved.get(done).cloned() } {
            done += 1;
            until(&dir.join(&command), Some(&feedback_turn));
            let mut agent = agent();
            agent.tasks.retain(|task| *task != command);
            agent.list_tasks();
            drop(agent);
            if let Some(ask) = field("ask").filter(|a| is_set(Some(a))) {
                write(&ask);
                answer_to(&stdin, &ask, None);
            }
            write(&after_command);
        }
        while stdin.recv().is_ok() {}
        if is_on("background") && agent().moved.is_empty() {
            write(&after_command);
        }
    }
    exit(code)
}
