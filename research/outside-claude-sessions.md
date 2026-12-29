# Finding and steering Claude sessions the factory did not start

Research for [issue 162](https://github.com/kurokeita/agents_farm/issues/162), part of the map in issue 149.

Date: 2026-12-29. Claude Code CLI 2.1.358. Observations were made on macOS 27 only, read-only: file and field names, and the process list. No transcript content was read, and no signal or input was sent to any process. Linux was not observed at all: every Linux statement below comes from the docs or is marked **Unverified**.

## Answer in short

- **Finding works, and there is a supported way.** `claude agents --json` lists every live session of the user on the machine with `pid`, `cwd`, `sessionId`, `name` and `status`. The transcript is `<config>/projects/<folder>/<sessionId>.jsonl`. Its lines carry `cwd` and `gitBranch`, and a `pr-link` line names the pull request. Working folder, branch and pull request tie the session to a work item with the rules the factory already has.
- **Stop works** with a signal, for any kind of session. It is the only one of the four that is fully possible from outside.
- **Pause works only as an operating-system freeze** (`SIGSTOP` and `SIGCONT`). Claude Code documents no pause. The factory's own Pause is a different thing: it ends the process and resumes the session later, which the factory must never do to a session that a person has open.
- **Interrupt (end the turn, keep the session) has no outside channel** for an interactive session. A signal ends the whole session. The only documented way in is a hook in the user's settings that stops the turn at the next tool call.
- **Feedback has one documented way into a live session:** cross-session messaging, over the session's inbox socket. The message arrives marked as coming from another session, not from the user. The line format of the socket is not documented. Resuming the session by id in a second process does not reach the live session, and can lose messages.
- The control channel the factory uses for its own agents (stream-json on stdin and stdout) cannot be attached to a process that someone else started.

## 1. What each kind of session leaves behind

### In the process list (observed, macOS)

| Kind | Command line | Terminal | Parent | Notes |
| - | - | - | - | - |
| Terminal CLI | `claude` (plus the flags the person typed) | a tty | the shell | Leader of its own process group. |
| Desktop app, Code tab | `<app support>/Claude/claude-code-fixed/<x>/claude.app/Contents/MacOS/claude --args-from-env` | none | `/Applications/Claude.app/Contents/Helpers/disclaimer --pgroup -- ...`, whose parent is the app | The real flags are not in the command line. The helper leads the process group. |
| VS Code extension | `<home>/.vscode/extensions/anthropic.claude-code-<version>-<platform>/resources/native-binary/claude --output-format stream-json --input-format stream-json --permission-prompt-tool=stdio ...` | none | the extension host | Same stream-json protocol the factory uses. No `-p` in the command line. |
| A program that uses `claude` headless (a plugin worker here) | `<home>/.local/bin/claude --output-format stream-json --input-format stream-json ...` | none | that program | The factory's own agents look like this, with `-p` and `--session-id`. |

- No command line carries the session id unless the starter passed `--session-id` or `--resume`. An interactive session never shows it.
- The working folder is not in `ps`. On macOS `lsof -a -d cwd -p <pid>` returns it (observed). On Linux `/proc/<pid>/cwd` is the usual way. **Unverified** on Linux.
- JetBrains was not observed, and its docs page was not read. **Unverified** how its sessions appear.
- Background sessions (`claude --bg`, `/bg`) run under a supervisor process and were not running here. **Unverified** how they appear in `ps`.

### The registry of running sessions (observed, and partly documented)

`<config>/sessions/<pid>.json` exists for every running session, one file per process, and the file name is the process id. The docs say only that `sessions/` "contains small files for each running session, including one used to detect concurrent sessions and crashes", that a file is removed when its session exits, and that crash leftovers can remain until a later session starts. The field names below are observed, not documented, so they can change:

`pid`, `sessionId`, `cwd`, `startedAt` (Unix ms), `procStart` (the process start time as text), `version`, `kind`, `entrypoint`, `status`, `statusUpdatedAt`, `updatedAt`, `name`, `nameSource`, `messagingSocketPath`, `peerProtocol`, `peerFeatures`, `pidDomain`, and, when present, `bridgeSessionId` (Remote Control is on) and `hostSessionId` (desktop app).

Observed values:

| Field | Values seen |
| - | - |
| `entrypoint` | `cli` (terminal), `claude-desktop`, `claude-vscode`, `sdk-cli` (headless, stream-json) |
| `kind` | `interactive` for all four, also for the headless ones |
| `status` | `idle`, `busy` |
| `messagingSocketPath` | `/tmp/cc-socks/<pid>.sock`, and the socket existed for every session |

- Beside each file sits `<pid>.<hex>.key`, 108 bytes, readable by the owner only. **Unverified** what it holds.
- `pid` plus `procStart` is the same pair the factory already records for its own agents, so a reused process id can be told apart.
- `entrypoint` tells the kinds apart without parsing `ps`. A factory agent would show as `sdk-cli`; the factory knows its own by pid and session id and must leave them out.

### The supported listing

`claude agents --json` prints "active sessions (interactive and background) as a JSON array" and works without a terminal. Documented fields: `cwd`, `kind` (`interactive` or `background`), `startedAt`; for a live process `pid` and `status` (`busy`, `waiting`, `idle`); `waitingFor` when waiting (for example `permission prompt`, `input needed`); `sessionId` and `name` when set; `id` and `state` for background sessions.

- Observed: it returned the same sessions as the registry files (one fewer, not looked into), with `pid`, `cwd`, `kind`, `startedAt`, `sessionId`, `name`, `status`.
- The docs call `<config>/jobs/<id>/state.json` "not a stable interface" and point to this command. It is the interface the factory should poll. The registry files are a fallback.
- The docs warn that a session in another container or on another machine that shares `<config>` can be missing from the list.

### On disk

Documented:

- Transcript: `<config>/projects/<folder>/<session>.jsonl`. `<folder>` is the working folder's absolute path with every non-alphanumeric character replaced by `-`. A name over 200 characters is cut to 200 and gets a hash. `<config>` is `~/.claude` unless `CLAUDE_CONFIG_DIR` is set.
- The VS Code extension shares the CLI's history, and the desktop app can resume a CLI session. Observed: desktop sessions write to the same `projects/` tree.
- `<config>/projects/<folder>/<session>/subagents/` and `tool-results/` hold subagent transcripts and large tool output.
- The line format "is internal to Claude Code and changes between versions". The supported ways to read a session are `claude -p --resume`, the `transcript_path` that hooks get, and the Agent SDK's `listSessions()`, `getSessionInfo()` and `getSessionMessages()`.
- Transcripts are deleted after `cleanupPeriodDays` (30 by default). Desktop Code tab transcripts are kept at any age by default.
- `claude -p --no-session-persistence` and `CLAUDE_CODE_SKIP_PROMPT_HISTORY` write no transcript. Observed: such a session is in the registry but has no file.
- `/cd` moves a session's transcript to the new folder's project folder.

Observed line types and fields that help the factory (names only):

| Line `type` | Useful fields |
| - | - |
| `user`, `assistant`, `attachment`, `system` | `sessionId`, `cwd`, `gitBranch`, `entrypoint`, `timestamp`, `version`, `isSidechain`, `uuid`, `parentUuid`; `permissionMode` on `user` |
| `pr-link` | `prNumber`, `prRepository`, `prUrl`, `timestamp` |
| `custom-title`, `ai-title`, `agent-name` | the session's name |
| `permission-mode`, `mode` | the current mode |
| `bridge-session` | `bridgeSessionId` (Remote Control) |
| `last-prompt` | `leafUuid` |

- Observed: for every live session with a transcript, `<folder>` equaled the encoded `cwd` of the registry file, and the transcript was found by `projects/*/<sessionId>.jsonl`.
- The first line of a file is not always a message (often `custom-title`), so read by `type`, never by position.

## 2. Tying a session to a work item

In order of trust:

1. **Working folder.** `cwd` from `claude agents --json`. If it is inside a clone or worktree of a project's repository, the session belongs to that project. `git -C <cwd> rev-parse --show-toplevel` and `git worktree list` give the worktree.
2. **Branch.** `git -C <cwd> branch --show-current` now, or `gitBranch` on the transcript's latest lines. A branch that carries the work item id, or that a pull request of the work item uses, ties the session to it.
3. **Pull request.** A `pr-link` line names the pull request the session created or touched. The docs confirm that sessions are linked to pull requests (`claude --from-pr <number>`). The factory already maps a pull request to its work item.
4. **Name.** `name` from the listing, or `custom-title`. Only a hint: a person or a model wrote it.
5. **The prompt text.** It may hold the work item id or URL. It is content, so the factory would have to read the transcript itself. Lowest trust, and the format is internal.

Limits:

- A session started in the main checkout, not a worktree, has only the branch at that moment to go on. `gitBranch` is per line, so a session that switched branches shows it.
- A desktop session can run in a worktree under `<project root>/.claude/worktrees/` (documented default).
- A session with no transcript (persistence off) can only be tied by `cwd` and branch.
- Several sessions can share one working folder. The factory then has several candidates for one work item.

A hook removes the guessing: see section 4.

## 3. How the factory steers its own agents

From "Agent runner" and "Run lifecycle" in `docs/spec.md`:

| Action | How |
| - | - |
| Feedback | One `user` message line on the agent's stdin. Read at the next tool boundary. |
| Interrupt | The same line with `"priority":"now"`. |
| Stop | `control_request` with subtype `interrupt` on stdin, close stdin, `SIGKILL` of the process group and its descendants after a missed grace period. |
| Pause | The same sequence as Stop. Resume later starts a new `claude -p --resume <session id>`. |

All four need the stdin and stdout pipes that the factory holds because it spawned the process. A process that another program started has those pipes connected to that program (a terminal, the desktop app, the extension host). The docs and the Agent SDK describe no way to attach to them: the SDK's `interrupt()` and streaming input work on a process the SDK itself started. So none of the four carries over as it is.

## 4. What the factory can do to a session it did not start

### Channels that exist

| Channel | Documented | What it can do | What it cannot do |
| - | - | - | - |
| Signals | Partly | Stop any session. Freeze and thaw any process. | End a turn and keep an interactive session. |
| Inbox socket (cross-session messaging) | Yes, the line format no | Put a text into a live session, on this machine, without Anthropic's servers. | Speak as the user, answer a permission prompt, run a slash command, interrupt. |
| Hooks in `<config>/settings.json` | Yes | Report every session to the factory. Stop a turn at a tool call. Add context for Claude. | Act between tool calls. Reach a session started with `--bare` or without user settings. |
| `claude stop`, `attach`, `logs`, `respawn` | Yes | Stop and read a **background** session. | Anything on an interactive session. |
| Resume by id in a second process | Yes | Continue the conversation after the first process ended. | Reach the live process. |
| Remote Control | Yes | A person drives the session from claude.ai or the mobile app. | Be used by a program: no public API is documented. |
| Channels (`--channels`) | Yes, research preview | Push events into a session. | Be added to a running session: the flag is read at launch. |

### Stop

- Headless (`claude -p`), documented: `SIGTERM` makes the CLI exit with code 143, leave the turn unfinished, kill the process tree of a running Bash command, and run `SessionEnd` hooks. The conversation is kept and can be resumed.
- Interactive, from the changelog (2.1.132): an external `SIGINT`, such as `kill -INT`, runs a graceful shutdown, restores the terminal and prints the `--resume` hint. So `SIGINT` from outside ends an interactive session. It is not the Esc key. `SIGTERM` on an interactive session is not documented. **Unverified**, expected to end it too.
- Background sessions: `claude stop <id>` (documented). "Ending the process of a `/background` session from outside Claude Code marks it stopped instead of the supervisor restarting it."
- Desktop and VS Code sessions: the signal reaches the child `claude`. What the app or the extension then shows, and whether it starts the process again, is **Unverified**.
- To a person typing: the session closes in front of them. Text in the prompt box is lost. The conversation is kept on disk.
- The factory's own kill walks the descendants because each Bash tool call has its own process group. The same holds here.

### Pause

- Claude Code has no pause for a live turn. The only thing with that effect is the operating system: `SIGSTOP` freezes the process, `SIGCONT` thaws it. This is general Unix behavior, and the docs say nothing about how Claude Code takes it. **Unverified:** whether an open API stream survives a long freeze, whether child processes (a running Bash command has its own process group and is not frozen with it) cause trouble, and what the desktop app or the extension host does with a child that stops answering.
- To a person typing: the terminal stops reacting. Keys pile up and arrive at once after the thaw. In the desktop app or VS Code the pane hangs.
- Ctrl+Z in a terminal session is the same thing by `SIGTSTP` (documented as "Unix process suspend"), and the shell then owns the job. A `SIGTSTP` from outside would drop the person back to their shell.
- The factory's own Pause (interrupt, exit, resume later) must not be copied: it would end the person's session, and the factory's resume would start a second process on a conversation the person may open again.

### Interrupt

- Interactive session: no outside channel. Esc and Ctrl+C are keys read from the terminal, not signals, and an external `SIGINT` ends the session.
- Headless session of another program: the docs say "To end the turn instead, send SIGINT". **Unverified** whether the process lives on after that; it depends on whether its stdin is still open.
- By hook, documented: a `PreToolUse` or `PostToolUse` hook that returns `"continue": false` with a `stopReason` stops the turn after the hook, and the person sees the reason. The session stays open at its prompt. The hook can be of type `http`, so the factory itself can answer it. This acts at the next tool call, not at once, and only in sessions that load the user's settings.
- To a person typing: the turn ends with the stop reason on screen. Their prompt box is not touched.

### Feedback

- **Inbox socket.** Each session binds a Unix socket ("a per-session socket on macOS and Linux, or a per-session named pipe on native Windows, never through Anthropic servers"), restricted to the user. The docs name it as the place for "a script or hook to post into a session". The path is `Peer address` in `/status`, `CLAUDE_CODE_MESSAGING_SOCKET` inside the session, and `messagingSocketPath` in the registry file (observed). Requires CLI 2.1.224 or later on macOS and Linux.
  - Delivery: "The receiving Claude reads the message between tool calls during an active turn. When the receiving session is idle, Claude Code starts a new turn with the message."
  - What the session makes of it: Claude is told it "came from another session, not from you". It "can't approve anything", a slash command in it does not run, and the session's own permission prompts still apply.
  - Inbound rules: `crossSessionInbound` is `accept`, `hold` or `refuse`. With nothing set, a session that prompts for permissions takes a message from a sender that claims no permission class, and a session in bypass mode holds it for the person's approval. The desktop app cannot show that approval, so a held message there expires (5 minutes by default).
  - **Unverified:** the JSON line a sender writes. The docs give only the optional first line `{"type":"auth","token":"<token>"}` and the rule that a complete line must arrive within 30 seconds. The token is per session and is exported only inside it.
  - A documented way around the unknown format: start a small `claude -p` agent and have it use the `SendMessage` tool to the named session. Claude then words the message, and it costs tokens.
  - To a person typing: a dim one-line notice `› Message from @<name>: ...` appears in the conversation. An idle session starts a turn by itself, which the person sees as Claude starting to work unasked. Text in the prompt box is not touched.
- **By hook**, documented: `additionalContext` from a `UserPromptSubmit`, `PreToolUse` or `PostToolUse` hook adds text to Claude's context as a system reminder, and a `Stop` hook that returns `"decision":"block"` with a `reason` makes Claude go on with that reason. Both act only when their event fires, so feedback waits for the next tool call, prompt or end of turn.
- **Resume by id does not do it.** `claude -p --resume <id> "text"` starts a second process on the same transcript. The live session never sees the text. The docs: "If you resume the same session in two terminals or two `claude -p` runs at the same time, both write to one transcript. When you resume that session later, messages from one of them can be missing." `--fork-session` avoids the damage but talks to a copy. For a running **background** session, `claude --resume <id> "text"` does hand the prompt to the live session, but only from a terminal: with piped input or output it "sends nothing and exits with status 1", so a daemon cannot use it.

### The four at a glance

| Action | Factory's own agent | Session the factory did not start | To a person typing in it |
| - | - | - | - |
| Interrupt | `priority: now` message or `interrupt` request on stdin | No direct way. By hook: `continue: false` at the next tool call | Turn ends with a reason shown. Prompt box untouched |
| Pause | Interrupt, exit, `--resume` later | Only `SIGSTOP` and `SIGCONT`, not documented by Claude Code | The window freezes until the thaw |
| Stop | Interrupt, close stdin, `SIGKILL` after the grace period | `SIGINT` or `SIGTERM` to the process; `claude stop <id>` for a background session | The session closes. Unsent text is lost. The conversation is kept |
| Feedback | `user` line on stdin | Inbox socket (format undocumented) or a `SendMessage` from a helper agent; by hook at the next event | A notice line. An idle session starts working by itself |

## 5. What this means for the map

- **Show, do not steer, is the safe floor.** Polling `claude agents --json` and reading `cwd`, branch and `pr-link` is enough to put a farmhand on a work item that the dev runs outside the factory, with its status (`busy`, `waiting`, `idle`) and what it waits for.
- **The transcript can be shown** from the `.jsonl` file, but its format is internal. The factory's own stream log is a different format (stream-json events), so a second reader is needed, and it can break on any CLI release.
- **Stop is the one action that is cheap and honest**, with the same process id and start time check the factory already uses.
- **Hooks are the only documented way to both find and steer every session**, with one install step in the user's settings: a `SessionStart` hook reports `session_id`, `transcript_path` and `cwd`, and tool hooks can stop a turn or pass feedback. That is a change to the dev's own Claude settings, so it needs consent in the map.
- **Feedback over the inbox socket** is the closest match to the factory's feedback, but it speaks as another session, and the wire format needs a spike before anything is built on it.

## Unverified

- Everything on Linux: process list shape, `/proc/<pid>/cwd`, socket folder, registry fields. Docs only say the sockets exist on Linux and that `/tmp/cc-socks-<uid>` is the fallback folder.
- The registry file's field names and the `.key` file are not documented.
- The JSON line format of a message on the inbox socket.
- `SIGTERM` and `SIGSTOP` on an interactive, desktop or VS Code session, and what the desktop app and the extension host do when their child stops or dies.
- Whether a headless process of another program survives a `SIGINT`.
- How background sessions and JetBrains sessions appear in the process list.
- Why `claude agents --json` listed one session fewer than the registry folder.
- That hook edits in `<config>/settings.json` reach sessions that are already running. The docs say the file watcher normally picks them up.

## Sources

- [Manage sessions](https://code.claude.com/docs/en/sessions.md): transcript path, resume, two writers on one transcript, resuming a running background session.
- [Explore the .claude directory](https://code.claude.com/docs/en/claude-directory.md): application data, `sessions/`, retention.
- [Manage multiple agents with agent view](https://code.claude.com/docs/en/agent-view.md): `claude agents --json`, `stop`, `attach`, the supervisor, where state is stored.
- [Message your other Claude Code sessions](https://code.claude.com/docs/en/cross-session-messaging.md): inbox socket, delivery, inbound controls.
- [Run Claude Code programmatically](https://code.claude.com/docs/en/headless.md): `SIGTERM` and `SIGINT` on a `-p` run.
- [Hooks reference](https://code.claude.com/docs/en/hooks.md): common input fields, events, `continue`, `stopReason`, `additionalContext`, hook types.
- [Remote Control](https://code.claude.com/docs/en/remote-control.md), [Channels](https://code.claude.com/docs/en/channels.md), [Desktop application](https://code.claude.com/docs/en/desktop.md), [Work with sessions (Agent SDK)](https://code.claude.com/docs/en/agent-sdk/sessions.md), [Keybindings](https://code.claude.com/docs/en/keybindings.md), [Changelog](https://code.claude.com/docs/en/changelog.md).
- `claude --help` and `claude agents --help` of CLI 2.1.358.
- `docs/spec.md` of this repository, "Agent runner".
- Read-only observation on one macOS machine: `ps`, `lsof`, file and key names under `<config>`.
