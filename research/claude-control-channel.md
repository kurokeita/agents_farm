# How a Rust process can drive Claude Code

Researched 2026-12-17 against Claude Code CLI 2.1.351.

## Recommendation

Have the Rust host spawn one `claude -p` child process per agent and speak
newline-delimited JSON on its stdin and stdout:

```
claude -p --input-format stream-json --output-format stream-json --verbose \
  --include-partial-messages --replay-user-messages \
  --permission-prompt-tool stdio --session-id <uuid chosen by the host>
```

After a restart, pass `--resume <session id>` in place of `--session-id`.
Combining the two flags is not verified.

This one channel covers all five needs: start, live transcript, questions and
permission prompts, mid-turn feedback, and resume. It needs no Node or Python
runtime. It is the same channel the official TypeScript and Python SDKs use
[S9][S10].

The main risk: the control part of that channel (`control_request`,
`control_response`, and the `stdio` value of `--permission-prompt-tool`) has no
standalone public specification. The docs only describe it through the SDK
reference. Keep the protocol code in one Rust module, pin the CLI version,
feature-detect with the `capabilities` array, and keep a small contract test.
If that risk is not acceptable, the fallback is a TypeScript sidecar on the
official Agent SDK (option B below).

## Sources and evidence labels

| Id | Source |
| :- | :- |
| S1 | `claude --help`, CLI 2.1.351, run locally |
| S2 | <https://code.claude.com/docs/en/headless> |
| S3 | <https://code.claude.com/docs/en/cli-reference> |
| S4 | <https://code.claude.com/docs/en/agent-sdk/overview> |
| S5 | <https://code.claude.com/docs/en/agent-sdk/user-input> |
| S6 | <https://code.claude.com/docs/en/agent-sdk/streaming-vs-single-mode> |
| S7 | <https://code.claude.com/docs/en/agent-sdk/sessions> |
| S8 | <https://code.claude.com/docs/en/agent-sdk/skills> |
| S9 | <https://code.claude.com/docs/en/agent-sdk/typescript> |
| S10 | Python SDK source, <https://github.com/anthropics/claude-agent-sdk-python> (`_internal/transport/subprocess_cli.py`, `_internal/query.py`, `_internal/permissions.py`, main branch) |
| S11 | <https://code.claude.com/docs/en/hooks> |
| S12 | <https://code.claude.com/docs/en/agent-sdk/agent-loop> |
| S13 | <https://code.claude.com/docs/en/agent-sdk/permissions> |
| S14 | <https://code.claude.com/docs/en/errors> |
| S15 | <https://code.claude.com/docs/en/authentication> |
| S16 | <https://code.claude.com/docs/en/sessions> |
| S17 | <https://agentclientprotocol.com/overview/introduction> |
| S18 | <https://github.com/agentclientprotocol/claude-agent-acp> (README and `package.json`) |
| S19 | crates.io API records for `agent-client-protocol`, `claude-agent-sdk-rs`, `ccwire` |
| P | Local probes on CLI 2.1.351. Main runs: `claude -p --input-format stream-json --output-format stream-json --verbose --safe-mode --model haiku --permission-prompt-tool stdio --replay-user-messages`. Not used: `--include-partial-messages`, `--session-id`. Separate run with normal settings and no prompt tool: one `initialize` control request and no prompt, to list commands. Separate run: `claude -p --resume <id>` |

Labels used below:

- **Documented**: an official doc page states it.
- **Source**: read in the official SDK source, not stated in the docs.
- **Observed**: seen in the local probe (P).
- **Inferred**: follows from two sources but not stated or observed as such.
- **Not verified**: could not be confirmed.

## 1. Start a headless session and run a slash-command skill

- `-p` runs Claude Code without the terminal interface. Documented [S1][S2].
- Working directory and environment are those of the child process. The SDK
  passes `cwd` and `env` straight to the subprocess spawn. Source [S10].
  Observed: the session reported the spawn directory as `cwd`, and a shell
  command inside the session saw an env var set by the host [P].
- The SDK removes the `CLAUDECODE` variable from the inherited environment
  before spawning. Source [S10]. A host that is itself started from inside a
  Claude Code session should do the same. Inferred.
- A `-p` run skips the workspace trust dialog and loads hooks, skills, plugins,
  MCP servers, and CLAUDE.md as an interactive session would. Documented [S1][S2].
  `--bare` skips most of that, does not run hooks, and does not use a
  subscription login. Documented [S2].
- To run a skill, start the prompt with `/skill-name`. "User-invoked skills and
  custom commands work." Documented [S2][S8]. Plugin skills are named
  `plugin:skill`. Documented [S8].
- Observed: in a headless session the `initialize` response listed installed
  plugin skills as commands named `plugin:skill` [P].
- Not verified: an end-to-end run of `/<plugin>:<skill> <args>` in headless
  mode. It is inferred from the two points above plus the documented skill
  argument substitution (`$ARGUMENTS`) [S8].
- An unknown `/name` does not fail. It is sent to the model as plain text, with
  a note that the command did not run. Documented [S8]. The host should check
  the name against `slash_commands` in `system/init` first.
- Limit: a skill that runs in a forked subagent, started by passing `/name` as
  the prompt, delivers its messages "together and in order after the forked
  skill finishes", not live. Documented [S2]. A skill that runs inline, or one
  Claude starts with the Skill tool, streams live.
- Useful flags, all Documented [S1][S3]: `--session-id <uuid>`,
  `--permission-mode`, `--allowedTools`, `--model`, `--plugin-dir`,
  `--setting-sources`, `--settings`, `--mcp-config`, `--append-system-prompt`,
  `--max-budget-usd`, `--no-session-persistence`.
- `--max-turns` and `--permission-prompt-tool` are in the CLI reference [S3]
  but are not listed by the local `--help` [S1]. The probe confirmed that
  `--permission-prompt-tool` is accepted [P].

## 2. Read the transcript as a live structured stream

- `--output-format stream-json` emits one JSON object per line. With
  `--verbose` and `--include-partial-messages` it also emits token-level
  `stream_event` objects. Documented [S2][S3].
- Core message types: `system` (subtype `init` first, with session id, model,
  tools, plugins, `slash_commands`, `capabilities`), `assistant` (one content
  block each: text, thinking, or `tool_use`), `user` (tool results, and replays
  of host input), `stream_event`, and `result` (ends each turn, with `subtype`,
  cost, usage, `session_id`). Documented [S2][S12].
- Other events arrive too, such as `system/api_retry`, `compact_boundary`,
  hook lifecycle events, task notifications, and rate-limit events. Documented
  [S2][S12]. Observed [P]. The parser must ignore unknown types.
- A message can follow a `result` and start another turn, so find results by
  `type`, do not stop reading at the first one. Documented [S2].
- Observed: `system/init` was emitted again at the start of each turn [P].
- Subagent messages carry `parent_tool_use_id`. Their text and thinking blocks
  are included only with `--forward-subagent-text`. Documented [S2][S3].
- `--replay-user-messages` echoes each stdin user message on stdout, which
  gives the dashboard one ordered stream. Documented [S3]. Observed, with
  `isReplay: true` on the echo [P].
- The same conversation is also written to a JSONL transcript file under the
  Claude config directory, in `projects/<encoded-cwd>/<session-id>.jsonl`.
  Documented [S7]. That file is a second source for rebuilding a dashboard
  after a host restart. Its line format is not documented as a contract. Not
  verified as stable.
- If the host reads slowly, Claude Code waits up to 30 seconds for queued
  output to drain before it exits. Documented [S2].

## 3. Questions and permission prompts

Both a tool permission prompt and an `AskUserQuestion` call take the same path
to the host. Documented for the SDK callback [S5]. There are three ways to
receive them in a non-SDK host.

### 3a. Control protocol on stdout and stdin (what the SDKs use)

- When an SDK has a `canUseTool` callback, it starts the CLI with
  `--permission-prompt-tool stdio` "so the CLI sends permission requests over
  the control protocol". Source [S10]. This flag value is not in the docs. Not
  documented.
- The CLI then writes a request line. Observed [P]:

```json
{"type":"control_request","request_id":"<id>","request":{"subtype":"can_use_tool",
 "tool_name":"AskUserQuestion","input":{"questions":[...]},
 "tool_use_id":"toolu_...","requires_user_interaction":true}}
```

- The host answers with one line on stdin. Source [S10], Observed [P]:

```json
{"type":"control_response","response":{"subtype":"success","request_id":"<same id>",
 "response":{"behavior":"allow","updatedInput":{...}}}}
```

- To deny: `"response":{"behavior":"deny","message":"<reason>"}`. Claude sees
  the message. Documented for the callback result [S5], wire shape from Source
  [S10].
- For `AskUserQuestion`, `updatedInput` must carry the original `questions`
  plus `answers`, a map from each question text to the chosen label or free
  text. Documented [S5]. Observed: the tool result read "Your questions have
  been answered" and the model used the answer [P].
- Each call has 1 to 4 questions with 2 to 4 options. Documented [S5].
- The request stays pending with no timeout until the host answers.
  Documented [S5][S9]. This suits a human inbox.
- The docs do acknowledge direct clients: "A client that drives the CLI's
  control protocol directly" [S9], and they describe the envelope
  `{ type: "control_request", request_id, request }` and the need to echo
  `request_id` [S9]. That is passing mention, not a specification.
- The response to `initialize` carries a `pending_permission_requests` array
  of complete `control_request` messages. Documented [S9]. The docs do not say
  this survives a host restart.
- Limit: an open question on this path is lost if the host dies. The host's
  death closes the child's stdin, and "Claude Code cancels the prompt as soon
  as the input ends". Documented for SDK session close [S2]. Only path 3c
  keeps a question open across a host restart.

### 3b. A permission MCP tool (fully documented)

- `--permission-prompt-tool mcp__<server>__<tool>` routes each prompt to an MCP
  tool the run loads. Documented [S3].
- The tool returns one text block whose text is `{"behavior":"allow"}` or
  `{"behavior":"deny","message":"..."}`, with optional `updatedInput`.
  Documented [S14].
- The Rust host would need to serve an MCP server (HTTP or a stdio helper).
- Limit: the prompt tool cannot approve an MCP tool marked as requiring user
  interaction. Documented [S3]. Whether `AskUserQuestion` answers can be
  returned this way through `updatedInput` is Not verified.

### 3c. A `PreToolUse` hook that returns `defer` (fully documented)

- Meant for "integrations that run `claude -p` as a subprocess". The hook
  defers the call, the turn ends with `stop_reason: "tool_deferred"` and a
  `deferred_tool_use` object, and the process can exit. The host later runs
  `claude -p --resume <id>`, and the hook returns `allow` with the answer in
  `updatedInput`. Documented [S11].
- Limits: the run still needs a permission host for `AskUserQuestion` to be
  offered, only one call can stay pending per response, there is no timeout,
  and the stored permission mode is not restored on resume. Documented [S11].
- This is the only path that survives a host restart while a question is open
  without holding a process.

### Where prompts never reach the host

- Hooks, deny rules, the permission mode, and allow rules are evaluated before
  the host is asked. Documented [S13].
- `AskUserQuestion` always falls through to the host, even when an allow rule
  matches, except in `dontAsk` mode, where it is denied. Documented [S13].
- `--permission-prompts none` removes `AskUserQuestion` from the session.
  Documented [S2].
- `AskUserQuestion` is not available in subagents. Documented [S5].
- With no permission host at all, a `-p` run denies anything that would
  prompt. Documented [S2][S11].
- Observed: on the test machine the session started in `auto` mode, so a Bash
  call ran without a `can_use_tool` request. Only `AskUserQuestion` produced
  one [P]. The host should set `--permission-mode` on purpose.

## 4. Inject feedback into a running session

- With `--input-format stream-json`, the host writes one user message per line
  to stdin at any time. Documented as a flag [S1][S3], shape from [S9][S10]:

```json
{"type":"user","message":{"role":"user","content":"<text>"},"parent_tool_use_id":null}
```

- "A message you send during tool calls reaches Claude after those tool calls
  finish. Claude then answers it and your earlier message in one response. If
  the turn ends first, Claude starts a new turn for it." Documented [S6].
- Observed: a message sent while an 8 second shell command ran was delivered
  right after the tool result, in the same turn, with one `result` [P].
- Observed: a message sent while the model was writing its final text, with
  no tool call left in the turn, was not merged. The turn ended and the
  message ran as a new turn [P].
- So default delivery is at the next tool boundary, not instant.
- The `priority` field on the user message changes this. Documented for the
  TypeScript type [S9]:
  - `"next"` or absent: read in the same turn once running tool calls finish.
  - `"later"`: held until the turn ends.
  - `"now"` with a `uuid` and `origin: {"kind":"human"}`: on CLI 2.1.286 or
    later, running work moves to the background and Claude reads the message in
    the same turn. Otherwise the turn is interrupted and the message is read
    next.
- Observed: a raw stdin line honors `priority: "now"` with `uuid` and
  `origin`. About 3 seconds after the message, the running shell command was
  moved to the background, and its tool result said so. Claude then answered
  the message. The command's output arrived later and started one more turn
  [P].
- Observed detail that differs from the doc wording: the stream showed a
  `result` with empty text between the backgrounding and the answer to the
  message, so a host saw three results, not one [P]. Count turns by `result`
  messages, not by prompts sent.
- Interrupt: send `{"type":"control_request","request_id":"<id>","request":{"subtype":"interrupt"}}`.
  Source [S10]. The interrupted turn ends with an `error_during_execution`
  result, the session stays open, and unread messages still reach Claude.
  Documented [S6]. `cancel_queued: true` drops queued messages when the
  `interrupt_cancel_queued_v1` capability is present. Documented [S9].
- `shouldQuery: false` appends context without starting a turn. Documented [S9].
- Other documented injection points: hook `additionalContext`, inserted as a
  system reminder at the point the hook fired [S11].
- Other control requests the SDK sends: `set_permission_mode`, `set_model`,
  `stop_task`, `mcp_status`. Source [S10].
- A queued message is not counted against a `--max-turns` limit that ended the
  prior turn. It starts a new turn. Documented [S3][S12].

## 5. Resume or continue after a crash or restart

- Sessions are saved to disk continuously. Documented [S16].
- `--session-id <uuid>` lets the host choose the id before spawning, so the id
  is known even if the process dies before `init`. Documented [S1][S3].
  Otherwise read `session_id` from `system/init` or any `result` [S7].
- `claude -p --resume <session-id>` restores the conversation. `--continue`
  takes the most recent session in the directory. `--fork-session` branches to
  a new id. Documented [S1][S2][S7]. Observed: a resumed run recalled content
  from the earlier run [P].
- `--resume` also accepts the absolute path of a transcript file. Documented
  [S2][S3].
- From CLI 2.1.223, lookup by id searches every project on the machine. The
  session file must be on the same machine. Documented [S7].
- Sessions persist the conversation, not the file system. Documented [S7].
- If the host itself crashes, the child's stdin and stdout close. A pending
  permission prompt or question is canceled when input ends. Documented
  [S2]. With both pipes closed, background commands and Monitor watches can
  stop with `Nothing reads the output any more`. Documented [S2]. Whether a
  turn in flight runs to its end after stdin closes is Not verified.
- Recovery after a host crash: make sure the old child has exited, then start
  `claude -p --resume <id>` with the id the host chose, and set
  `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1` if the turn should continue without
  a new prompt.
- SIGTERM leaves the turn in progress unfinished and exits with code 143.
  SIGINT or an interrupt request ends the turn cleanly first. Documented [S2].
- On resume, the interrupted turn is left as is and the next prompt drives the
  conversation. Set `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1` to have Claude Code
  continue the interrupted turn. Documented [S2].
- A `-p` resume does not restore the stored permission mode, so pass
  `--permission-mode` again. Documented [S11].
- Two processes resuming one session at once write to one transcript and can
  lose messages. Use `--fork-session` for parallel runs. Documented [S16].
- Sessions are deleted by a retention sweep, after 30 days by default
  (`cleanupPeriodDays`). Documented [S11].
- A crash can end with no `result`, or with one whose cost fields are zero.
  Documented [S12].
- A background subagent, background shell command, or workflow that ended
  with the previous process "shows up in the resumed transcript as a note that
  it didn't finish". Documented [S16].

## 6. Options, limits, and recommendation

### A. CLI subprocess with stream-json in both directions (recommended)

- No extra runtime. The Rust host needs process spawning and `serde_json`.
- Officially pointed to for other languages: "To drive the same agent loop
  from a language other than Python or TypeScript, run the CLI as a
  subprocess" [S4]. That sentence names `-p` with `--output-format json`, not
  the bidirectional mode.
- Limits:
  - The control protocol and the `stdio` prompt-tool value are undocumented as
    a contract (section 3a). They can change between CLI versions.
  - The host must write its own message types and ignore unknown ones.
  - SDK conveniences are absent: in-process hooks and custom tools need
    `hook_callback` and `mcp_message` control requests [S10]. Use settings-file
    hooks and external MCP servers instead.
- Mitigations: pin the CLI version, check `capabilities` in `system/init`
  ("Check it to feature-detect instead of comparing version strings" [S2]),
  and keep a contract test like the probe used here.
- Lower-risk variant: keep stream-json for transcript and feedback, and use
  3b or 3c for prompts so that only documented features are used.

### B. Sidecar on the official Agent SDK (TypeScript or Python)

- Official SDK languages are Python and TypeScript only. Documented [S4].
- Gives `canUseTool`, `interrupt()`, `setPermissionMode()`, `streamInput()`,
  session listing, and typed messages, all documented [S5][S6][S7][S9].
- The SDK itself spawns the bundled Claude Code binary as a subprocess
  [S4][S9][S12], so this adds a process, it does not remove one.
- Limits: a Node or Python runtime on the machine, one more hop, and the Rust
  host must define its own protocol to the sidecar. The Python `canUseTool`
  example needs a dummy hook workaround to keep the stream open [S5].
- Choose this if protocol stability matters more than a single-binary host.

### C. Agent Client Protocol (ACP)

- ACP is JSON-RPC over stdio between a client and a coding agent [S17].
- A Rust crate exists: `agent-client-protocol` 5.9.0, repository
  `agentclientprotocol/rust-sdk` [S19].
- Claude Code has no ACP flag in `--help` [S1], and the docs index has no ACP
  page (searched `llms.txt`). Hidden flags are possible. Not verified.
- The adapter `@agentclientprotocol/claude-agent-acp` "implements an ACP agent
  by using the official Claude Agent SDK" and depends on
  `@anthropic-ai/claude-agent-sdk` [S18]. It supports permission requests,
  custom slash commands, session resume, and cancel [S18]. It is published by
  the ACP organization, not by Anthropic. It can be built as a standalone
  executable [S18].
- Limits: still a JavaScript layer in the middle, a third-party adapter, and
  an editor-oriented protocol. Whether it exposes `AskUserQuestion` and
  mid-turn message priority is Not verified.

### D. Community Rust crates

- No official Rust SDK exists [S4].
- Unofficial crates wrap the same stream-json protocol, for example
  `claude-agent-sdk-rs` 0.6.4 (last updated 2026-02) and `ccwire` 0.1.3
  [S19]. Their quality, maintenance, and license were not reviewed. Not
  verified. They carry the same protocol risk as option A plus a dependency.

### E. Other

- `claude --bg`, `claude attach`, `claude logs`, `claude stop`: background
  sessions managed by the CLI. `--bg` cannot be combined with `-p` [S1][S3].
  The output is terminal text, not a structured stream. Not suitable.
- One `claude -p --resume` process per turn with `--output-format json`: fully
  documented and simple, but it cannot inject mid-turn feedback.
- Managed Agents: hosted by Anthropic through the API [S4]. Out of scope for a
  localhost factory that runs local skills.

### Authentication note (flagged, not interpreted)

- The Agent SDK overview states: "Unless previously approved, Anthropic does
  not allow third party developers to offer claude.ai login or rate limits for
  their products, including agents built on the Claude Agent SDK. Use the API
  key authentication methods" [S4].
- `claude setup-token` creates a long-lived token for `CLAUDE_CODE_OAUTH_TOKEN`
  "for CI pipelines and scripts" [S15].
- `--bare` uses only `ANTHROPIC_API_KEY` or `apiKeyHelper` [S1][S2].
- Which of these applies to a personal single-user tool is a terms question
  for the owner to settle. This research does not answer it.

## Open items

1. End-to-end run of a plugin skill with arguments in headless mode, and
   whether that skill runs forked (which delays its transcript).
2. Whether a turn in flight finishes after the host dies and stdin closes.
3. Whether path 3b can answer `AskUserQuestion`.
4. Stability of the on-disk transcript line format.
5. `--session-id` combined with `--resume`.
