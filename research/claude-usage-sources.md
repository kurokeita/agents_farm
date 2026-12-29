# How the factory can read Claude's 5-hour and 7-day usage

Research for issue #202, part of map #149. Done on 2026-12-29 on macOS (arm64) with Claude Code 2.1.358, logged in with a claude.ai subscription.

## Answer

Run `claude -p "/usage" --output-format stream-json --verbose` and read the `usage_report` object on the assistant message. It needs no live session, costs no tokens, and returns the share used and the reset time of the 5-hour session and of the 7-day window as structured data. The docs mark `usage_report` as experimental, so the factory must treat a missing or changed report as "usage unknown", not as an error.

The status line's `rate_limits` data is the only source the docs describe without an "experimental" mark, but it exists only inside a live interactive session, so a daemon cannot rely on it.

## Sources compared

| Source | No live session, from a daemon | Freshness | Cost and risk |
| --- | --- | --- | --- |
| `claude -p "/usage"` with `stream-json` (`usage_report`) | Yes (run here, not under launchd or systemd) | Fetched on the call. Claude Code may serve bars saved within the past 60 minutes, and may be refused a new fetch for a while | 0 tokens, about 7 s per call. Documented as experimental |
| Status line `rate_limits` on stdin | No: needs an interactive session, and appears only after its first API response | Updated on each assistant message and when a window resets | Free. The dev's own status line command would have to write the data to a file |
| `rate_limit_event` in the stream of a run | Only while a run is going | Per event | Free, already in the stream the factory reads. Has one `utilization` and one `resetsAt`, with no documented unit and no window name |
| `system/api_retry` with `usage_limit` | Only while a run waits on a limit | Only when the limit is hit | Free. Gives the reset time and window type, never the share used |
| Files in the Claude folder | No file holds it | - | - |
| `claude auth status` | Yes | - | No usage data at all |
| OpenTelemetry metrics, hooks | - | - | No share used and no reset time |
| The usage endpoint that Claude Code itself calls | Yes | Live | Undocumented, needs the dev's OAuth token read from the Keychain or the credentials file. Not called. Not recommended |

## 1. `claude -p "/usage"` (run)

What was run, from an empty scratch folder, stdin closed:

```sh
claude -p "/usage" --output-format stream-json --verbose < /dev/null
```

Result: exit 0, `num_turns` 0, `total_cost_usd` 0, every token count 0. The stream holds one `assistant` message with the keys `local_command_run`, `local_command_source`, `message`, `usage_report`. The report, with the values replaced by examples:

```json
{
  "session": { "total_cost_usd": 0, "model_usage": {} },
  "rate_limits": {
    "limits": [
      { "kind": "session", "group": "session", "percent": 23,
        "resets_at": "2026-12-29T13:00:00+00:00", "scope": null,
        "severity": "normal", "is_active": false },
      { "kind": "weekly_all", "group": "weekly", "percent": 39,
        "resets_at": "2027-01-02T11:00:00+00:00", "scope": null,
        "severity": "normal", "is_active": true },
      { "kind": "weekly_scoped", "group": "weekly", "percent": 36,
        "resets_at": "2027-01-02T11:00:00+00:00",
        "scope": { "model": { "display_name": "<model>" }, "surface": null },
        "severity": "normal", "is_active": false }
    ],
    "extra_usage": { "is_enabled": false, "monthly_limit": null,
      "used_credits": null, "utilization": null, "currency": "USD" }
  }
}
```

- `kind: "session"` is the 5-hour session. `kind: "weekly_all"` is the 7-day window. `weekly_scoped` rows are per-model weekly limits.
- `percent` is 0 to 100. `resets_at` is an ISO 8601 string or null. This matches the `SDKUsageReport` type in the TypeScript SDK reference, which marks it experimental.
- The same message also carries the text a person sees (`Current session: 23% used ... resets ...`), in the machine's time zone. Parse the report, not the text.

A second run with a bare environment and no user settings:

```sh
env -i HOME="$HOME" PATH="<dir of claude>:/usr/bin:/bin" \
  claude -p "/usage" --output-format json --setting-sources "" \
  --strict-mcp-config --no-session-persistence < /dev/null
```

Result: exit 0 in 7.3 s wall time, cost 0. It found the login with only `HOME` and `PATH` set. `--output-format json` gives only the text in `result` and **no** `usage_report`, so the factory needs `stream-json`.

Notes:

- Without `--setting-sources ""` the call runs every SessionStart hook of the dev's settings and plugins. Without `--no-session-persistence` each call leaves a session on disk.
- The docs do not say that `/usage` works with `-p`. The SDK reference says only that a command such as `/usage` sent as a prompt arrives as an assistant message. It works in 2.1.358.
- Freshness, read only: the costs page says that `/usage` may show "last-known usage" saved within the past 60 minutes, and that Claude Code can be refused a new fetch of plan limits until a stated time. So a poll every few minutes is the most that makes sense, and the factory should show when the reading was taken.

## 2. Status line `rate_limits` (read, and seen in use)

Read in the status line docs. The dev's own status line command on this machine already reads these four fields, which confirms the names.

- `rate_limits.five_hour.used_percentage`, `rate_limits.five_hour.resets_at`, `rate_limits.seven_day.used_percentage`, `rate_limits.seven_day.resets_at`.
- `used_percentage` is 0 to 100. `resets_at` is Unix epoch seconds. Note that this is not the format of `usage_report`.
- The field appears only for claude.ai subscribers (the docs name Pro, Max and Ultra), and only after the first API response of the session. Each window can be absent on its own.
- The command runs at session start, on each new assistant message, when a window reaches its reset, and on an optional `refreshInterval`. Updates are debounced at 300 ms.
- The docs do not say that a status line runs in `-p` mode. Nothing a daemon starts can be counted on to feed it.

To use it, the dev's status line command would have to write its stdin to a file that the factory reads. That is a change to the dev's own Claude settings, it is stale whenever no interactive session is open, and the factory cannot tell how stale.

## 3. Events in a run's stream (read)

The factory already reads `stream-json` from each run.

- `rate_limit_event` (TypeScript SDK reference, `SDKRateLimitEvent`): `rate_limit_info` with `status` (`allowed`, `allowed_warning`, `rejected`), optional `resetsAt` and `utilization`. "Emitted when the session encounters a rate limit." No unit, and no field that says which window. The string is in the 2.1.358 binary. No such event was seen, since no run was made that reached a limit.
- `system/api_retry` (headless docs): `error` can be `rate_limit`. An optional `usage_limit` object has `resets_at` in Unix seconds and an optional `rate_limit_type` such as `seven_day`, only while a retry waits for a reset and with `CLAUDE_CODE_RETRY_WATCHDOG` set (2.1.348 or later).

Both tell the factory that a limit was hit and when it ends. Neither gives a steady reading of the share used.

## 4. Files in the Claude folder (run)

Searched the top level of the Claude folder and its `cache`, `state`, `metrics`, `sessions` and `daemon` folders for `five_hour`, `seven_day` and `rate_limits`. The only match was the dev's own status line script. `stats-cache.json` holds local activity and token counts per day and model, not plan limits. `policy-limits.json` holds organization policy, not usage. Credential files were not opened.

## 5. Other places with no usage data (read)

- `claude auth status` prints the auth method and the login's expiry as JSON. No plan usage. `claude --help` lists no usage command.
- OpenTelemetry metrics cover sessions, tokens, cost and active time. No quota metric.
- Hook inputs carry no share used and no reset time. `StopFailure` can match `rate_limit`, and `Notification` has `quota_auto_resume_*` types, both without structured limit fields in the parts read.

## 6. The endpoint (not called)

The 2.1.358 binary contains the string `oauth/usage` once, and response header names such as `anthropic-ratelimit-unified-5h-reset`, `-7d-reset` and `-status`. So Claude Code reads usage from an OAuth endpoint and from headers on API responses. Neither is documented for third parties. Calling the endpoint would mean reading the dev's OAuth token from the Keychain or the credentials file and refreshing it. It was not called, and the factory should not call it: source 1 gives the same data through the supported binary.

## Open unknowns

- **Under launchd and systemd.** The bare-environment run worked from a terminal session. Whether `claude` reads the login from the Keychain inside a launchd agent is the same open point as in the daemon research (#151). Nothing was run on Linux.
- **How often it may be polled.** The docs name a 60-minute last-known cache and a refusal to fetch again, with no numbers for the rate. Not probed.
- **Stability.** `usage_report` is experimental, and `/usage` in `-p` mode is not stated in the docs. A Claude Code update can change or remove either.
- **Other plans.** Seen with one subscription plan only. Not seen: an API-key login, a Team or Enterprise seat, a gateway spend limit, or an exhausted window (`severity` and `is_active` then).
- **What `is_active` means.** Not defined in the parts of the docs that were read. It was false for the 5-hour row and true for the 7-day row.
- **`rate_limit_event` in the CLI stream.** Only the SDK type was read. Its `utilization` unit and which window it means are unknown.

## Sources

- Status line: <https://code.claude.com/docs/en/statusline>
- Headless mode: <https://code.claude.com/docs/en/headless>
- CLI reference: <https://code.claude.com/docs/en/cli-reference>
- Commands: <https://code.claude.com/docs/en/commands>
- Costs: <https://code.claude.com/docs/en/costs>
- TypeScript SDK reference (`SDKUsageReport`, `SDKRateLimitEvent`): <https://code.claude.com/docs/en/agent-sdk/typescript>
- Monitoring: <https://code.claude.com/docs/en/monitoring-usage>
- Hooks: <https://code.claude.com/docs/en/hooks>
- `claude --help`, `claude auth --help` and the two runs above, Claude Code 2.1.358.

The docs pages were read through a fetch tool that returned the long pages in part. The parts on `rate_limits`, `SDKUsageReport`, `SDKRateLimitEvent`, `/usage` and `api_retry` were read word for word. The later parts of the hooks, monitoring and CLI reference pages were not.
