# The factory answers on remote names behind a Tailscale Service, and a password lets a device in

v1 answered under `localhost` and `127.0.0.1` only. Phase 2 leaves that, so that the dev can reach the farm from a phone: the factory also answers under each remote name that the dev typed, such as `farm.<tailnet>.ts.net`. It still listens on loopback only. The way in is a Tailscale Service named `farm`, hosted by a second, tagged `tailscaled` that the factory runs as its child. Two layers let a remote caller in. The tailnet policy decides who may connect, with one grant from the dev's user to the Service. The factory's own password decides who is let in, and a browser that gave it is a trusted device for 14 days from its last request. The factory reads none of Tailscale's identity headers. We chose this because the farm has one user, so the grant already says who that is, and the password is the one gate that the factory keeps itself.

The rule for one request:

- Under `localhost` or `127.0.0.1`, the desk: it passes, with no password.
- Under a remote name: it passes only from a trusted device. This holds for the dev's own machine too.
- Under any other name: status 403.

## Considered Options

- **Plain `tailscale serve` under the machine's own name:** the first plan. Rejected because the name then carries the machine's name, and because another local process on port 443 takes a request that the machine sends to its own name. A Service has its own name and its own address.
- **The dev's own machine as the tagged host of the Service:** a Service needs a tagged host. Rejected because a tagged machine is no longer the dev's user in the tailnet policy: in the trial it lost every other Service of the tailnet. The second `tailscaled` carries the tag, runs as the dev's user with no root, and leaves the machine's own Tailscale as it was.
- **A list of tailnet logins in Settings, checked against the identity headers:** the first decision on access. Rejected because the grant in the tailnet policy already does that job for one user, a request from a tagged device carries no such header, and any local process that reaches the loopback port can forge one.
- **Asking for the password again before a write, such as Publish:** rejected. A remote device gets the same confirms as the desk, and the 14 days of a trusted device are the only gate.
- **A count of wrong passwords per caller:** not possible. Every remote request reaches the factory from the same loopback address. So one count holds for all: after 5 wrong tries in a row, every try is refused for 15 minutes.

## Consequences

- The check on the `Host` header stays, with a longer list of names, and every request is checked anew. The factory never asks Tailscale for its name.
- The desk passes with no check, as in v1. Any local process and any user of the machine is the desk.
- Four things are desk only, and the factory refuses them under a remote name: the password and the remote names with the switch of remote access, adding and removing a project, any project field that names a folder on the machine, and the folder listing. A remote caller may do everything else.
- Whoever holds an unlocked trusted device can publish, reply on a tracker and remove the other devices. One Remove, from the desk or from another trusted device, ends it. A password change removes every trusted device.
- The cookie of a trusted device does not stop a forged request. The origin check on every `/api` request and on the login does, at the desk and under a remote name alike. That check also keeps another site from spending the 5 tries.
- There are two processes to keep up: the factory and its `tailscaled`. The setup needs a `tailscaled` binary beside the Tailscale app, one browser login by the dev, the Service `farm` that the dev defines in the admin console, and three entries in the tailnet policy that the dev pastes there. The second `tailscaled` counts as one more device on the tailnet.
- Only the full name works over HTTPS, and it lands in the public Certificate Transparency log. The first request for a new certificate waits many seconds, so the setup fetches the certificate ahead.
- While the `tailscaled` is down, logged out or not approved, a caller only gets a timeout. The factory cannot tell that caller anything. It tells the dev with a Notice.
- Requests from an untagged device still arrive with identity headers. The factory ignores them, so nothing may come to depend on them.
- Tailscale Services are in public beta and need client 1.86 or later.
- Not confirmed by a trial: that the grant alone keeps out a caller who is not the dev's user, the whole setup on Linux, and the factory's own page behind the Service. The trials ran on macOS with a stand-in server.
