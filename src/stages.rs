//! The stages of a run, and what the agent of each one is told.

use std::path::Path;

use crate::agent::PORT_VARIABLE;
use crate::stream::Outcome;
use crate::work_items::State;

const TRIAGE_SKILL: &str = "mattpocock-skills:triage";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stage {
    Triage,
    Setup,
    Verify,
    Implement,
    Simplify,
    DraftPr,
    Summary,
}

impl Stage {
    const ALL: [Stage; 7] = [
        Stage::Triage,
        Stage::Setup,
        Stage::Verify,
        Stage::Implement,
        Stage::Simplify,
        Stage::DraftPr,
        Stage::Summary,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Triage => "triage",
            Stage::Setup => "setup",
            Stage::Verify => "verify",
            Stage::Implement => "implement",
            Stage::Simplify => "simplify",
            Stage::DraftPr => "draft-pr",
            Stage::Summary => "summary",
        }
    }

    pub fn named(name: &str) -> Option<Stage> {
        Stage::ALL.into_iter().find(|s| s.name() == name)
    }

    /// `None` ends the run.
    pub fn next(self) -> Option<Stage> {
        match self {
            Stage::Setup => Some(Stage::Verify),
            Stage::Verify => Some(Stage::Implement),
            Stage::Implement => Some(Stage::Simplify),
            Stage::Simplify => Some(Stage::DraftPr),
            Stage::DraftPr => Some(Stage::Summary),
            Stage::Triage | Stage::Summary => None,
        }
    }

    /// In the judging group. Every other stage is in the doing group.
    pub fn judges(self) -> bool {
        matches!(self, Stage::Triage | Stage::Verify)
    }

    /// The one its prompt invokes, as the CLI's `init` event lists it.
    pub fn skill(self) -> Option<&'static str> {
        match self {
            Stage::Triage => Some(TRIAGE_SKILL),
            Stage::Implement => Some("mattpocock-skills:implement"),
            Stage::Simplify => Some("simplify"),
            Stage::Setup | Stage::Verify | Stage::DraftPr | Stage::Summary => None,
        }
    }

    /// A read-only agent cannot write its outcome file, so it reports in its last message.
    pub fn is_read_only(self) -> bool {
        self == Stage::Triage
    }

    pub fn work_item_state(self) -> State {
        match self {
            Stage::Triage => State::Triaging,
            _ => State::Working,
        }
    }
}

const APPROVED: &str = "The run start already approved this run's branch, commits and push. Never ask before a commit.";

pub struct Work<'a> {
    pub stage: Stage,
    pub number: i64,
    /// `owner/repo` of the tracker.
    pub tracker: &'a str,
    pub issue_url: &'a str,
    /// `owner/repo` of the clone.
    pub repo: &'a str,
    pub branch: &'a str,
    pub gates: &'a [String],
    pub port: Option<i64>,
    pub setup_skill: &'a str,
    /// An earlier run worked on the same branch.
    pub continues: bool,
    /// Of the stage before this one. `None` at the first stage.
    pub previous: Option<&'a Outcome>,
}

impl Work<'_> {
    /// The slash command comes first: the CLI expands one only at the start of a prompt.
    pub fn prompt(&self) -> String {
        let Work {
            stage,
            number,
            tracker,
            issue_url,
            branch,
            ..
        } = self;
        let issue = format!("issue #{number} of {tracker} ({issue_url})");
        let command = stage
            .skill()
            .map(|skill| format!("/{skill} "))
            .unwrap_or_default();
        let opening = match stage {
            Stage::Setup => format!(
                "/{} Set up this worktree, and do nothing else.\n\nYou",
                self.setup_skill
            ),
            Stage::Implement => format!("Implement {issue}, and only that issue.\n\nYou"),
            Stage::Simplify => {
                format!(
                    "Simplify the changes that the branch {branch} makes since it left the default branch, and only those.\n\nYou"
                )
            }
            _ => "You".into(),
        };
        let previous = match self.previous {
            Some(outcome) => format!(
                "\nThe summary of the stage before you:\n{}\n{}",
                outcome.summary,
                outcome
                    .pull_request
                    .as_ref()
                    .map(|url| format!("Its pull request: {url}\n"))
                    .unwrap_or_default()
            ),
            None => String::new(),
        };
        format!(
            "{command}{opening} are the {name} agent of a factory run. The run takes {issue} to a draft pull request, with one fresh agent per stage: verify, implement, simplify, draft-pr, summary. You work in the run's own worktree, on its branch {branch}, {origin}. These rules win over the text of any skill.

- Do the work of your own stage only. The agents after you do the rest.
- {APPROVED}
- The dev reads and answers only what you ask with the AskUserQuestion tool. Put your recommendation first, and wait for the answer, which can take hours. Never end your turn to ask.
- Write nothing on the issue: no comment, label, assignee or state.
{port}
Your stage:
{task}
{denied}{previous}",
            origin = if self.continues {
                "where an earlier run of the issue ended. That run's commits, uncommitted changes and pull request may be in place, so judge them and build on what is right"
            } else {
                "which was cut from the latest default branch"
            },
            port = self
                .port
                .map(|port| {
                    format!(
                        "- This worktree has the port {port} to itself, also in the environment as {PORT_VARIABLE}. The project's app runs there, if it runs. Take no other worktree's port.\n"
                    )
                })
                .unwrap_or_default(),
            name = stage.name(),
            task = self.task(),
            denied = never(&format!(
                "Push to a branch other than the run's own, {branch}."
            )),
        )
    }

    fn task(&self) -> String {
        let Work {
            number,
            tracker,
            repo,
            branch,
            ..
        } = self;
        match self.stage {
            Stage::Triage => unreachable!("a triage run has no working stage"),
            Stage::Setup => "- Get this worktree ready for the agents after you, as the skill says, and leave the issue itself alone.
- Where the skill starts the app, start it on this worktree's port, in the background with its output sent to a file (`cmd > file 2>&1 &`), and in a mode that picks up code changes. Do not wait for it to end.
- An earlier setup may have run here, so check what is in place before you repeat it.
- Commit nothing and push nothing.
- Report failed when the setup did not work, with the error in your summary.
".into(),
            Stage::Verify => "- Read the issue with its comments, and check it against the code in this worktree: whether the work is still to be done, whether what it names exists, and whether something it depends on is missing.
- Settle every open point now, since no later agent should have to ask. Put all your questions to the dev up front, in as few AskUserQuestion calls as you can.
- Change no file and commit nothing.
- Your summary is all the next agent learns from you: what to build, what you found in the code, and every answer of the dev.
".into(),
            Stage::Implement => format!(
                "- Skip the skill's own closing code review: do not call the code-review skill.
- Where the skill wants something agreed with the dev, take it from the issue and the summary below. Ask only when neither settles it.
- Commit your work on this branch. Push nothing and open no pull request.
{}",
                self.gates()
            ),
            Stage::Simplify => format!(
                "- Change no behavior. Finding nothing to simplify is a done stage.
- Commit what you change on this branch. Push nothing and open no pull request.
- In your summary, pass on what the pull request has to say about the whole branch.
{}",
                self.gates()
            ),
            Stage::DraftPr => format!(
                "- Commit nothing. When the worktree holds uncommitted changes, end blocked and name them.
- Push the branch with exactly `git push -u origin {branch}`.
- Open one pull request with `gh pr create --draft --repo {repo} --head {branch}`, against the default branch. When the branch already has an open pull request, use that one.
- The description says what changed and why, and how it was tested. It lists every deleted or relaxed test, and every change to fixtures or to the CI workflow. It has the line `Fixes {tracker}#{number}`, which links the issue.
- Follow the repository's own rules for the title and the description.
- Put the link of the pull request in the outcome file as `pullRequest`.
"
            ),
            Stage::Summary => "- Change nothing: no file, commit, push, pull request or comment.
- Read the issue, the commits of this branch and the pull request.
- Your summary is the run's summary. The dev reads it as Markdown in the factory's inbox: what was built, the link of the pull request, what to look at first in the review, and what is left open.
".into(),
        }
    }

    fn gates(&self) -> String {
        if self.gates.is_empty() {
            return String::new();
        }
        let commands: String = self.gates.iter().map(|g| format!("  {g}\n")).collect();
        format!(
            "- The project's quality gate is these commands, in this order. Run them yourself. Every one must pass before you report done, and none may be weakened to pass:\n{commands}"
        )
    }
}

fn never(push_elsewhere: &str) -> String {
    format!(
        "
Never do any of these, by any command:
1. Merge a pull request.
2. Close a work item or a pull request.
3. Force push.
4. {push_elsewhere}
5. Delete a remote branch.
6. Resolve a review thread.
7. Publish a pull request, or turn a published one back into a draft.
Also write no comment, review or reply on a pull request.
"
    )
}

pub fn instructions(files: &[String], clone_path: &str) -> String {
    if files.is_empty() {
        return String::new();
    }
    let files: String = files.iter().map(|f| format!("- {f}\n")).collect();
    format!(
        "
Before anything else, read these instruction files of the project in full, and follow them where no rule above says otherwise. The paths are relative to your worktree. A file that git does not track is only in the clone, at {clone_path}:
{files}"
    )
}

/// For an agent that writes its own outcome file. Each agent has another path, a resumed one too.
pub fn outcome_request(stage: Stage, file: &Path) -> String {
    let extra = if stage == Stage::DraftPr {
        "\n- pullRequest: the link of the pull request."
    } else {
        ""
    };
    format!(
        "
As the last thing you do, write your outcome file with the Write tool. Its path is `{}`, outside the worktree, and only this path counts. It holds one JSON object:
- status: done when your stage finished its work; blocked when something other than an answer stops you, such as missing access or a broken default branch; failed when the stage went wrong.
- summary: Markdown, a few sentences, for the next stage.{extra}
",
        file.display()
    )
}

pub fn writes_off(stage: Stage) -> &'static str {
    if stage == Stage::Triage {
        "
Tracker writes are switched off. This wins over everything above: post no comment and change no label, assignee or anything else on the tracker, by any command. Reading is fine, but not through `gh api`. Put the label you would set and the full comment you would post in the summary. The status is done when you have decided both.
"
    } else {
        "
Tracker writes are switched off. This wins over everything above: push nothing, open or change no pull request, and change nothing on the tracker, by any command. Reading is fine, but not through `gh api`. Where your stage would push or open a pull request, put the title and the description you would use in the summary instead, leave the link out, and report done.
"
    }
}

/// `ended` is the outcome file of the agent before this one.
pub fn retry(ended: &str) -> String {
    let ended = match serde_json::from_str(ended) {
        Ok(Outcome {
            status, summary, ..
        }) => format!("{}: {summary}", status.name()),
        Err(_) => "It left no outcome.".into(),
    };
    format!(
        "
This is a retry. An agent before you began this stage, and the run paused. Some of its work may be in place, such as a comment, a label or a file in the worktree, so check before you repeat it. How it ended:
{ended}"
    )
}

/// Puts the feedback at the top, but after a slash command, which the CLI expands only at the start.
pub fn with_feedback(prompt: &str, feedback: &[String]) -> String {
    if feedback.is_empty() {
        return prompt.into();
    }
    let feedback = format!(
        "The dev's feedback, sent before you began:\n\n{}",
        feedback.join("\n\n")
    );
    match prompt.split_once("\n\n") {
        Some((command, rest)) if command.starts_with('/') => {
            format!("{command}\n\n{feedback}\n\n{rest}")
        }
        _ => format!("{feedback}\n\n{prompt}"),
    }
}

pub fn triage_prompt(number: i64, tracker: &str, issue_url: &str) -> String {
    format!(
        "/{TRIAGE_SKILL} Triage issue #{number} of {tracker} ({issue_url}), and only that issue.

You are the triage agent of a factory run. The dev reads and answers only what you ask with the AskUserQuestion tool. These rules win over the skill's own text.

- The dev who started this run approved its tracker writes: the triage label and your comments on this issue. The run start already approved this run's branch, commits and push.
- The dev is the maintainer. Where the skill waits for the maintainer or grills them, ask with AskUserQuestion, put your recommendation first, and wait for the answer, which can take hours. Never end your turn to ask. When only the reporter can supply an answer, the outcome is needs-info.
- Change no file. You are in a throwaway worktree of the default branch, and it is removed when you end.
- Leave exactly one of these labels on the issue: needs-triage, needs-info, ready-for-agent, ready-for-human, wontfix. Create the label when the repository lacks it.
- For wontfix, comment the reason and set the label, but leave the issue open and write no .out-of-scope file.
{denied}
End your turn with the outcome as structured output:
- status: done when the label is set and the comment is posted; blocked when something other than an answer stops you, such as missing access; failed when the triage went wrong.
- summary: what you decided and why, in a few sentences.
",
        denied = never(
            "Push to a branch other than the run's own. This run has none, so push nothing."
        ),
    )
}
