# Daemon mode: what a background factory needs on macOS and Linux

Research date: 2026-12-29. Ticket: issue 151. Scope: run the released
`agents_farm` binary in the background and start it at login, on macOS and
Linux, when the binary is installed through Homebrew.

## How to read this file

- Sources are the local macOS man pages `launchd.plist(5)` and `launchctl(1)`,
  the Homebrew source and docs, the systemd man pages, and the docs of `gh`,
  `az` and Claude Code. Each claim carries a tag such as `[L1]` (see Sources).
  `[repo]` means the code or spec of this repository.
- Versions on the research machine: Homebrew 7.0.23, `gh` 2.108.0, `azure-cli`
  2.90.0, Claude Code 2.1.358. The systemd pages are the `latest` ones.
- Nothing was installed, loaded or started. No claim here was confirmed by
  running a service. Facts about Linux were read, not run.
- **Unverified** marks a claim that no source read for this file states. They
  are collected in "Unverified items" near the end.

## Short answer

1. One `service do` block in the Homebrew formula covers both systems.
   Homebrew turns it into a launchd agent on macOS and a systemd user unit on
   Linux, and `brew services start agents_farm` registers it to start at
   login `[H1][H2][H3]`.
2. Neither launchd nor systemd runs a shell. The daemon gets no shell profile,
   so `PATH` must be set in the unit. Homebrew's helper covers the Homebrew
   and system folders but not `~/.local/bin`, where the native installer puts
   `claude` `[H4][C2]`.
3. `az` finds its login everywhere: plain files under `~/.azure` `[A1][A2]`.
   `claude` on Linux does too: `~/.claude/.credentials.json` `[C1]`. `gh` on
   both systems and `claude` on macOS use the system credential store
   `[G1][C1]`. Whether a background job can read it there is **Unverified**.
   Each tool has a documented way around the store.
4. Without a log path, output goes to `/dev/null` on macOS `[L1]` and to the
   journal on Linux `[S2]`.
5. Both managers stop the daemon with SIGTERM, then SIGKILL after a timeout
   `[L1][S3]`. systemd also signals every child, launchd only the job's own
   process group `[L1][S3]`.
6. `brew upgrade` does not restart a running service. The old process keeps
   running until `brew services restart agents_farm` `[H5]`.
7. On Linux the daemon ends at logout unless lingering is on
   (`loginctl enable-linger`) `[S5][S6]`.

## What the binary does today

These facts decide what a service manager must supply `[repo]`.

- It binds `127.0.0.1` on `AGENTS_FARM_PORT` and prints two lines at start:
  the address on stdout, the data folder and poll interval on stderr
  (`src/main.rs`). It writes no log file of its own.
- It installs no signal handler. SIGTERM ends it at once with the default
  action, with no graceful shutdown (`src/main.rs` calls `axum::serve`
  without one).
- It starts `claude`, `gh`, `az`, `git`, `sh` and `curl` by bare name, so each
  is found through `PATH` (`src/agent.rs`, `src/projects.rs`, `src/setup.rs`).
- Agents and setup scripts start in their own process groups
  (`process_group(0)` in `src/agent.rs` and `src/setup.rs`).
- It takes a lock on the data folder at start, and at start it kills agents
  left from before a restart (spec, "orphan cleanup at startup").
- It reads `AGENTS_FARM_*` from its environment. `AGENTS_FARM_ENV_FILE` names
  a file that it reads live, but only for `AGENTS_FARM_TRACKER_WRITES`
  (`src/tracker_writes.rs`).

## Option 1: a launchd agent written by hand (macOS)

- **Unit file:** `~/Library/LaunchAgents/<label>.plist`, "Per-user agents
  provided by the user" `[L1]`. The file must be owned by the user who loads
  it and must not be writable by group or world `[L2]`.
- **Load and unload:** `launchctl bootstrap gui/<uid> <plist>` and
  `launchctl bootout gui/<uid>/<label>`. `launchctl enable` and `disable`
  persist across boots `[L2]`.
- **Start at login:** an agent with no `LimitLoadToSessionType` counts as
  `Aqua` `[L3]`, and "Aqua agents are loaded only when a user has logged in at
  the GUI" `[L2]`. `RunAtLoad` starts the job when it is loaded, and
  `KeepAlive` set to true restarts it when it exits and implies `RunAtLoad`
  `[L1]`.
- **Must not daemonize:** the job must not fork and exit in the parent
  `[L1]`. The factory already stays in the foreground.
- **PATH and environment:** only what the plist's `EnvironmentVariables`
  dictionary holds, as strings, plus what launchd itself sets `[L1]`.
  `launchctl setenv` sets a variable for all later jobs of the caller's
  context `[L2]`. The man pages do not state the default `PATH` or whether
  `HOME` is set. See Unverified items.
- **Output:** launchd redirects stdio to `/dev/null` on its own. The keys
  `StandardOutPath` and `StandardErrorPath` map stdout and stderr to files,
  which launchd creates `[L1]`.
- **Stop signal:** SIGTERM, then SIGKILL after `ExitTimeOut` seconds. The
  default timeout is "system-defined" `[L1]`. When the job dies, launchd kills
  the processes left in the job's process group, unless
  `AbandonProcessGroup` is true `[L1]`. Agents and setup scripts of the
  factory are in other process groups, so that rule does not reach them.
- **Before login and after logout:** an agent in the `gui` domain exists only
  with a GUI login `[L2]`. A job in `/Library/LaunchDaemons` with `UserName`
  runs from boot as that user `[L1]`, but outside any login session `[L3]`.

## Option 2: `brew services` (macOS and Linux)

- **Where it comes from:** a `service do` block in the formula. Its `run`
  field is the command. With a block, Homebrew generates the plist and the
  unit itself `[H1]`. The formula of this repository
  (`scripts/render-formula.sh`) has no such block yet `[repo]`.
- **Unit file:** at install, Homebrew writes both files into the formula's
  keg `[H6]`. `brew services start` then installs the file under
  `~/Library/LaunchAgents` on macOS or `~/.config/systemd/user` on Linux, the
  places it calls "started at login" `[H2]`. With `sudo` it uses
  `/Library/LaunchDaemons` or `/usr/lib/systemd/system` and the service runs
  as root unless set otherwise `[H2]`. The factory needs the dev's logins, so
  the user form is the one that fits.
- **File name:** Homebrew 7.0.23 names the job `sh.brew.<formula>` and still
  looks for the older `homebrew.mxcl.<formula>` (plist) and
  `homebrew.<formula>` (unit) `[H7]`. So the name depends on the Homebrew
  version, unless the block sets it with `name macos:` and `linux:` `[H1]`.
- **Start:** on macOS, `launchctl enable` then `launchctl bootstrap` into
  `gui/<uid>`. Over SSH, or through sudo, Homebrew uses `user/<uid>` and warns
  `[H3][H8]`. On Linux, `systemctl --user start` then `enable` `[H3][H9]`.
- **Generated plist:** `RunAtLoad` only when the block says `run_at_load`,
  `KeepAlive` from `keep_alive`, and always `LimitLoadToSessionType` with all
  of `Aqua`, `Background`, `LoginWindow`, `StandardIO` and `System` `[H10]`.
- **Generated unit:** `Type=simple`, `WantedBy=default.target`.
  `keep_alive true` becomes `Restart=on-failure`, not `always`, so that a
  manual stop holds `[H11]`.
- **PATH and environment:** none unless the block sets
  `environment_variables`. The helper `std_service_path_env` gives
  `<prefix>/bin:<prefix>/sbin:/usr/bin:/bin:/usr/sbin:/sbin` `[H4]`. That
  finds a Homebrew `gh`, `az` and `git`. It does not find
  `~/.local/bin/claude` `[C2]`.
- **Per-user overrides:** `~/.homebrew/services/<formula>.env`, one
  `KEY=value` per line, `#` for comments. Homebrew merges it over the
  formula's variables when it generates the file, skips it when it is
  writable by group or world, and applies it at the next
  `brew services restart`. It persists across upgrades `[H2][H4]`. This is
  the place for a `PATH` with `~/.local/bin` (written as a full path) and for
  `AGENTS_FARM_*` values. The source shows no expansion of `~` or `$HOME` in
  a value `[H4]`.
- **Output:** `log_path` and `error_log_path` become `StandardOutPath` and
  `StandardErrorPath` on macOS and `StandardOutput=append:` and
  `StandardError=append:` on Linux `[H10][H11]`. Without them, the defaults
  of each system apply: `/dev/null` and the journal.
- **Stop:** `brew services stop` runs `launchctl bootout` on macOS and
  `systemctl disable --now` on Linux, then removes the installed file, so the
  service no longer starts at login. `--keep` leaves it registered, and
  `brew services kill` stops it but keeps it registered `[H2][H12]`.
  `stop_timeout` becomes `ExitTimeOut` and `TimeoutStopSec` `[H10][H11]`.
- **Run once:** `brew services run` starts the service without registering
  it at login `[H2]`.

## Option 3: a systemd user unit with lingering (Linux)

- **Unit file:** `~/.config/systemd/user/<name>.service` ("User
  configuration"), or `$XDG_CONFIG_HOME/systemd/user` when that is set. A
  package installs to `/usr/lib/systemd/user` `[S1]`.
- **Start at login:** `systemctl --user enable` reads `WantedBy=` in
  `[Install]` and links the unit into the target's `.wants/` folder. systemd
  itself does not read `[Install]` at run time `[S1]`.
- **Lingering:** with `loginctl enable-linger`, "a user manager is spawned
  for the user at boot and kept around after logouts" `[S5]`. Without it, the
  user's service manager ends after the last session of the user ends, by
  default 10 seconds later (`UserStopDelaySec`) `[S6]`, and the daemon with
  it.
- **PATH and environment:** no shell runs the command, and `ExecStart` needs
  an absolute path or a bare name that systemd resolves on a fixed search
  path `[S4]`. The built-in `PATH` of the system manager is
  `/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin`. A distribution may set
  another for the user manager `[S2]`. A user service inherits the user
  manager's environment, gets `XDG_RUNTIME_DIR`, and typically gets `HOME`,
  `LOGNAME` and `SHELL` that way `[S2]`.
- **Setting variables:** `Environment=` in the unit, `EnvironmentFile=` for
  a file (a leading `-` makes it optional, `$HOME` is not expanded, `%h`
  is) `[S2]`, or `~/.config/environment.d/*.conf` for every service of the
  user manager `[S7]`. The page warns that environment variables are "not
  suitable for passing secrets" `[S2]`.
- **Output:** stdout goes to the journal by default and stderr follows
  stdout `[S2]`. `StandardOutput=append:<path>` writes a file instead `[S2]`.
- **Stop signal:** SIGTERM (`KillSignal=`), then SIGKILL after
  `TimeoutStopSec=`, whose default comes from the manager's
  `DefaultTimeoutStopSec=` `[S3][S4]`. `KillMode=` defaults to
  `control-group`: every process of the unit gets the signal `[S3]`. That
  includes agents and apps that a setup script started, which the factory
  today keeps away from Ctrl-C on the host `[repo]`. `KillMode=process` or
  `mixed` changes that `[S3]`. A unit that Homebrew generates cannot set
  `KillMode=` `[H11]`.

## Do `gh`, `az` and `claude` find their logins?

| Tool | Where the login is | Needs from the daemon | Way around the store |
| --- | --- | --- | --- |
| `az` | Plain files under `$AZURE_CONFIG_DIR`, default `$HOME/.azure`. The token cache is encrypted only on Windows `[A1][A2]`. | `HOME` | Not needed |
| `claude`, Linux | `~/.claude/.credentials.json`, mode 0600, or under `CLAUDE_CONFIG_DIR` `[C1]` | `HOME` | Not needed |
| `claude`, macOS | The login Keychain. When the Keychain rejects the write, for example when it is locked in an SSH session, the plain file above `[C1][C2]` | A session that can read the Keychain | `CLAUDE_CODE_OAUTH_TOKEN` from `claude setup-token`, a one-year token for places without a browser login `[C1]` |
| `gh`, macOS | The system credential store `[G1]`, reached through `/usr/bin/security` `[G3]` | A session that can read the Keychain | `gh auth login --insecure-storage` (plain file), or `GH_TOKEN` `[G1][G2]` |
| `gh`, Linux | The system credential store `[G1]`: the Secret Service D-Bus interface, as GNOME Keyring provides it `[G3]`. Plain file when no store is found `[G1]` | A running, unlocked Secret Service, or the plain file | The same two |

- `gh` waits up to 60 seconds for the credential store before it gives up
  `[G4]`. The factory's own limit for a tracker call is 60 seconds too
  (`AGENTS_FARM_TRACKER_TIMEOUT_MS`) `[repo]`.
- A token in `GH_TOKEN` "takes precedence over previously stored
  credentials" `[G2]`. `CLAUDE_CODE_OAUTH_TOKEN` ranks above the login of
  `/login` `[C1]`.
- A claude.ai login ends at a date that use does not extend. The docs say
  that renewing early "matters most for sessions that run unattended", and
  `claude -p` warns on stderr in the last 10 days `[C1]`. A daemon needs to
  surface that.
- On macOS a launchd agent has a per-session security context, and a
  per-user (Background) agent a per-user one `[L3]`. No source read here says
  which of them can read the login Keychain without a prompt. See Unverified
  items.

## What a Homebrew upgrade does to a running daemon

- Homebrew has no code that restarts a service on upgrade. When the service
  runs, the caveats say "To restart <formula> after an upgrade:
  `brew services restart <formula>`" `[H5]`. The `upgrade` section of the
  manual says nothing about services `[H2]`.
- So the old process keeps running the old binary and its embedded page
  until the dev restarts it.
- The file under `~/Library/LaunchAgents` or `~/.config/systemd/user` is the
  one from the last `brew services start` or `restart`. A changed `service`
  block reaches it only at the next restart `[H3]`.
- With `keep_alive`, a crash after the upgrade starts the new binary, when
  the block runs `opt_bin/"agents_farm"`, the path that follows the linked
  version.
- A restart is a stop and a start. The stop ends the host at once (see "What
  the binary does today"), and the next start kills the agents that are left
  and brings their runs up as the spec says for a restart `[repo]`.

## A service block that fits, as a sketch

Not run. For the spec to decide on.

```ruby
service do
  run opt_bin/"agents_farm"
  keep_alive true
  environment_variables PATH: std_service_path_env
  log_path var/"log/agents_farm.log"
  error_log_path var/"log/agents_farm.log"
end
```

Open points that this file cannot settle: how `claude` in `~/.local/bin`
gets onto `PATH` (the `.env` override, or the factory resolves it), whether
the factory should handle SIGTERM, and whether the Linux unit needs
`KillMode=` and with it a unit of its own in place of the generated one.

## Unverified items

1. The default `PATH` of a launchd job with no `EnvironmentVariables`, and
   whether launchd sets `HOME` and `USER` for an agent. The man pages state
   neither.
2. Whether `gh` and `claude` can read the login Keychain from a launchd
   agent without a prompt: in the `gui/<uid>` domain after a GUI login, and
   in `user/<uid>` (SSH, no GUI login). The Claude Code docs cover only a
   rejected write.
3. Whether a Secret Service is running and unlocked for a lingering user
   with no login session on Linux, and so whether `gh` finds its token there.
4. Whether launchd reaches processes outside the job's process group at
   stop, and so whether agents survive `brew services stop` on macOS.
5. The value of "system-defined" for `ExitTimeOut` on macOS and of
   `DefaultTimeoutStopSec=` on a given distribution.
6. Whether launchd rotates or limits a `StandardOutPath` file. The man page
   names no rotation.
7. What happens to a running process when `brew cleanup` removes the old keg
   after an upgrade.
8. Whether a logout on current macOS ends a `gui/<uid>` agent, and how. The
   only source read, `[L3]`, describes Mac OS X 10.5.
9. Whether `git` over SSH finds an agent socket (`SSH_AUTH_SOCK`) from a
   service on either system. Outside the ticket, but a remote `git` call
   needs it when the clone uses SSH.
10. All of Option 3 and the Linux half of Option 2 on a real Linux machine.

## Sources

- `[L1]` `launchd.plist(5)`, local man page, macOS (page dated 30 July 2019)
- `[L2]` `launchctl(1)`, local man page, macOS
- `[L3]` Apple Technical Note TN2083, "Daemons and Agents" (archived, written
  for Mac OS X 10.5):
  <https://developer.apple.com/library/archive/technotes/tn2083/_index.html>
- `[H1]` Homebrew Formula Cookbook, "Service files":
  <https://docs.brew.sh/Formula-Cookbook>
- `[H2]` Homebrew manual, `services`: <https://docs.brew.sh/Manpage>
- `[H3]` Homebrew source, `Library/Homebrew/services/cli/start.rb`
- `[H4]` Homebrew source, `Library/Homebrew/service/environment.rb`
- `[H5]` Homebrew source, `Library/Homebrew/caveats.rb` (`service_caveats`)
- `[H6]` Homebrew source, `Library/Homebrew/formula_installer.rb`
  (`install_service`)
- `[H7]` Homebrew source, `Library/Homebrew/service/names.rb`
- `[H8]` Homebrew source, `Library/Homebrew/services/system.rb`
  (`domain_target`, `user_path`, `boot_path`)
- `[H9]` Homebrew source, `Library/Homebrew/services/system/systemctl.rb`
- `[H10]` Homebrew source, `Library/Homebrew/service/launchd.rb`
- `[H11]` Homebrew source, `Library/Homebrew/service/systemd.rb`
- `[H12]` Homebrew source, `Library/Homebrew/services/cli/stop.rb`
- `[S1]` `systemd.unit(5)`:
  <https://www.freedesktop.org/software/systemd/man/latest/systemd.unit.html>
- `[S2]` `systemd.exec(5)`:
  <https://www.freedesktop.org/software/systemd/man/latest/systemd.exec.html>
- `[S3]` `systemd.kill(5)`:
  <https://www.freedesktop.org/software/systemd/man/latest/systemd.kill.html>
- `[S4]` `systemd.service(5)`:
  <https://www.freedesktop.org/software/systemd/man/latest/systemd.service.html>
- `[S5]` `loginctl(1)`:
  <https://www.freedesktop.org/software/systemd/man/latest/loginctl.html>
- `[S6]` `logind.conf(5)`:
  <https://www.freedesktop.org/software/systemd/man/latest/logind.conf.html>
- `[S7]` `environment.d(5)`:
  <https://www.freedesktop.org/software/systemd/man/latest/environment.d.html>
- `[G1]` `gh auth login`: <https://cli.github.com/manual/gh_auth_login>
- `[G2]` `gh help environment`:
  <https://cli.github.com/manual/gh_help_environment>
- `[G3]` `zalando/go-keyring` README, the library that `gh` wraps:
  <https://github.com/zalando/go-keyring>
- `[G4]` `gh` source, `internal/keyring/keyring.go`:
  <https://github.com/cli/cli/blob/trunk/internal/keyring/keyring.go>
- `[A1]` "MSAL-based Azure CLI":
  <https://learn.microsoft.com/en-us/cli/azure/msal-based-azure-cli>
- `[A2]` "Azure CLI configuration options":
  <https://learn.microsoft.com/en-us/cli/azure/azure-cli-configuration>
- `[C1]` Claude Code docs, "Authentication":
  <https://code.claude.com/docs/en/authentication>
- `[C2]` Claude Code docs, "Troubleshoot installation and login":
  <https://code.claude.com/docs/en/troubleshoot-install>
- `[repo]` This repository at `main`: `docs/spec.md`, `src/main.rs`,
  `src/agent.rs`, `src/setup.rs`, `src/projects.rs`, `src/tracker_writes.rs`,
  `scripts/render-formula.sh`
