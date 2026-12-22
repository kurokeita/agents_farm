# Agents run in the auto permission mode

Every agent the host spawns runs with `--permission-mode auto`. The first spec said `bypassPermissions`, but an organization's managed Claude settings can disable that mode, and the CLI then falls back to `default` without an error. The host denies every permission prompt, so an agent in `default` mode cannot write a label or a comment. `auto` is allowed under such a policy and runs ordinary commands without a prompt.

## Considered Options

- **`bypassPermissions`:** no command is ever checked. Rejected because the mode silently does not exist on a machine whose policy disables it.
- **Let the host approve every permission prompt:** works in `default` mode. Rejected because it would rebuild the bypass that the policy forbids.

## Consequences

- An automated check can block a command the agent needs. The agent then goes on without it or ends blocked, and the run pauses.
- The deny list still holds. A denied `git push` was tested in `auto` mode on CLI 2.1.354.
