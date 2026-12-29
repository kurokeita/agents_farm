# Tailscale: serving a local process and identifying its callers

Research date: 2026-12-29. Resolves issue #150. Scope: a single-user factory
that today serves a page, an API and an event stream on one localhost port, and
that a phone on the same tailnet should reach over HTTPS.

## How to read this file

- Sources are Tailscale's official docs and the `tailscale/tailscale` source at
  commit `b3c6c81` on `main` (read on the research date, not run). Each claim
  carries a tag such as `[D1]` (docs) or `[C1]` (code), listed under Sources.
- No `tailscale` command was run. Nothing here was confirmed on a real tailnet.
- Source on `main` can be ahead of a released client. Where a behavior depends
  on new code, the claim says so.
- **UNVERIFIED** marks a claim that no source read for this file states, or
  that two sources disagree on. They are collected near the end.

## Short answers

1. Use `tailscale serve` in front of the localhost port. tailscaled ends TLS,
   gets and renews the certificate, and proxies plain HTTP to `127.0.0.1`. The
   process keeps its loopback listener and needs no TLS code.
2. One HTTPS name reaches it: `<machine>.<tailnet>.ts.net`. No short name, no
   IP address, no custom domain.
3. The process learns the caller from the request headers
   `Tailscale-User-Login`, `Tailscale-User-Name` and
   `Tailscale-User-Profile-Pic`, which tailscaled sets after it strips any
   copy that the caller sent.
4. A caller on the tailnet cannot forge those headers through Serve. Anything
   that reaches the backend port directly can forge all of them. That means
   every process and every OS user on the machine itself, as long as the
   backend listens only on loopback.
5. A request from the machine itself has two shapes. Straight to
   `127.0.0.1:<port>` it carries no Tailscale header at all. Through the
   machine's own `ts.net` name it passes Serve, and by the code it is likely to
   carry the machine owner's login (UNVERIFIED, see U1).
6. No paid plan is needed as far as the sources say. One admin setting is
   needed: HTTPS certificates on the DNS page of the admin console, with
   MagicDNS on.

## Option A: `tailscale serve` in front of the localhost port

Command shape: `tailscale serve --bg <port>`. HTTPS on port 443 is the
default. [D2]

| Question | Answer |
| --- | --- |
| Who ends TLS | tailscaled on the machine. It serves the connection with its own `http.Server` over TLS and gets the certificate itself. [C1] [D2] |
| Certificate | Let's Encrypt, for the machine's tailnet DNS name, provisioned automatically. [D1] [D3] The private key stays on the machine. [D3] |
| Backend | Plain HTTP to `127.0.0.1:<port>`. The docs say that only `http://127.0.0.1` is supported for proxies. [D2] |
| Persistence | With `--bg` the config survives a reboot and a restart of Tailscale. Without it, Serve ends with the command. [D2] |
| Who may run it | Forwarding a port needs no root. [D1] On Linux the user has to be root or the operator set by `tailscale set --operator=<user>`. [D4] |

### Host names

- HTTPS answers only `<machine>.<tailnet>.ts.net`. The docs list this as a
  limit: DNS names are restricted to the tailnet's domain. [D1]
- No `https://<machine>` short name: a certificate cannot cover a bare host
  name. [D3]
- No `https://100.x.y.z`: tailscaled picks the certificate and the config by
  the TLS server name, and refuses a handshake without one ("no SNI
  ServerName"). [C2]
- Plain HTTP mode (`--http`) does accept the short MagicDNS name, because
  tailscaled appends the tailnet suffix to the `Host` header before the
  lookup. [C3] [D2] It has no TLS, so it is no fit for a page that needs a
  secure context.
- A Tailscale Service (`--service=svc:<name>`) gives a second stable name,
  `<service>.<tailnet>.ts.net`. The host must be a tagged device and an admin
  must approve it. [D5] This is too heavy for one dev machine, and tagging the
  machine removes its user identity.
- The machine name is published in the public Certificate Transparency log
  once a certificate is issued. [D3]

### What the backend receives

For each proxied request tailscaled does this, in order [C4] [C5]:

1. Keeps the caller's `Host` header (`Out.Host = In.Host`).
2. Sets `X-Forwarded-Host`, `X-Forwarded-Proto` and `X-Forwarded-For`. It
   overwrites what the caller sent. `X-Forwarded-For` is the caller's tailnet
   address.
3. Deletes `Tailscale-User-Login`, `Tailscale-User-Name`,
   `Tailscale-User-Profile-Pic`, `Tailscale-Funnel-Request` and
   `Tailscale-Headers-Info` from the incoming request, including variants
   with `_` in place of `-` and any letter case.
4. Looks up the source address with its own `WhoIs`. If the node is found and
   is not tagged, it sets the three identity headers plus
   `Tailscale-Headers-Info`.

Header values: the login name (for example `alice@example.com`), the display
name, and the profile picture URL. A value with non-ASCII characters is
RFC 2047 Q-encoded. [D1] [C5]

Cases with no identity headers:

- The caller is a tagged device. [D1] [C5]
- The request came through Funnel. It carries `Tailscale-Funnel-Request: ?1`
  and nothing else. [D1] [C5]
- `WhoIs` finds no node for the source address. [C5]

Case that surprises: a user from another tailnet who accepted a share of the
machine does get identity headers, with their own login. [D1] So "a login
header is present" is not an authorization check. The process has to compare
the login with its own allow list.

The backend sees every connection come from loopback, opened by tailscaled.
The peer address says nothing about the caller.

### Optional: app capabilities

`--accept-app-caps` forwards chosen capabilities from the tailnet policy
(grants) in the header `Tailscale-App-Capabilities`. Serve strips an incoming
copy. Needs client v1.92 or later. [D1] [C5] Not needed for a single user.

## Option B: the process listens on the tailnet address itself

The process binds `100.x.y.z:<port>` (or the IPv6 tailnet address) and speaks
TLS on its own.

| Question | Answer |
| --- | --- |
| Who ends TLS | The process. It needs a TLS stack and the certificate files. |
| Certificate | `tailscale cert <machine>.<tailnet>.ts.net` writes a Let's Encrypt certificate and key. It expires after 90 days and the process owner must renew it and reload it. [D3] [D4] |
| Host names | The same single `ts.net` name, since that is the only name the certificate covers. [D3] A plain HTTP listener would answer any name or the IP. |
| Caller identity | No headers. The process asks tailscaled who owns the peer address: `tailscale whois --json <ip>:<port>` [D4], or `GET /localapi/v0/whois?addr=<ip>:<port>` on the local API. [C6] The answer holds `Node`, `UserProfile` and `CapMap`. [C7] |
| Local API access | A Unix socket on Linux and for the open source tailscaled on macOS. [C8] The macOS app from the App Store or the standalone package uses a localhost TCP port and a token from a "sameuserproof" file instead. [C9] The caller needs read permission on the local API. [C6] |

Costs compared with option A: TLS and renewal code in the process, a bind that
fails until Tailscale is up and has its address, and two different local API
transports for macOS and Linux. `tsnet` avoids all three but is a Go library,
so a Rust process cannot use it. [C10]

A middle road exists: `tailscale serve --tcp` or `--tls-terminated-tcp`
forwards raw TCP to the loopback backend. On `main`, tailscaled registers the
forwarded connection so that the backend can call `whois` on the loopback
source address and port that it sees. [C11] The released version that first
carries this is UNVERIFIED (U4). `--proxy-protocol` is the documented way to
hand the client address to a TCP backend. [D2]

## What a caller can forge

Through Serve, a caller on the tailnet:

- Cannot forge the three identity headers, `Tailscale-App-Capabilities` or
  the `X-Forwarded-*` headers. tailscaled deletes or overwrites them. [C4] [C5]
- Can send any other header, any path and any `Host` header. Over HTTPS the
  config is chosen by the TLS server name, not by `Host`, and `Host` is passed
  on unchanged. [C3] [C4] A `Host` or `Origin` check in the process is a
  defense against browser attacks, not a proof of identity.
- Is identified as the owner of the calling device, not as the person holding
  it. Anyone with the unlocked phone is that user.

Around Serve, straight to the backend port:

- Every header can be forged. The docs say so: a caller that reaches the
  service directly "could trivially provide their own values" for the
  headers, and a loopback-only listener limits tampering to "other services
  running on the Serve device". [D1]
- So the backend must listen on loopback only, and every local process and
  every OS user on the machine stays able to forge an identity. For a
  single-user dev machine that equals today's trust in localhost.

The source address itself: WireGuard config lists, per peer, the prefixes that
the peer may originate traffic from. [C12] Tailscale's docs do not state in
one sentence that a peer cannot spoof another node's tailnet address
(UNVERIFIED, U5). Access rules are enforced on the receiving device. [D6]

## A request from the machine itself

Three shapes:

1. **To `127.0.0.1:<port>`.** It never touches tailscaled. No identity
   headers, no `X-Forwarded-*`, unless the local caller made them up.
2. **To the machine's own `ts.net` name.** This traffic goes through the
   kernel, not through the tunnel. tailscaled opens a normal OS listener on
   each of its tailnet addresses for each served port "purely for connections
   from the machine itself". [C13] Not in userspace-networking mode. [C13] The
   handler takes the connection's remote address and runs the same Serve
   path. [C13]
3. **Which identity shape 2 gets** is UNVERIFIED (U1). The lookup table that
   `WhoIs` uses holds the machine's own addresses as well as its peers. [C14]
   If the kernel picks the tailnet address as the source, the request carries
   the machine owner's login, the same as a request from the owner's phone. A
   comment in the header code says the opposite, that the local machine gets
   no identity. [C5] Test this before the spec depends on either answer.

Consequence for the design: the process cannot tell "local" from "remote" by
the peer address, since both arrive from loopback. It can tell by the headers:
a request without `X-Forwarded-For` did not come through Serve, as long as
only tailscaled and trusted local callers reach the port.

## Plans and admin settings

| Need | Plan | Admin action |
| --- | --- | --- |
| MagicDNS | All plans. [D7] | On by default for tailnets made on or after 2022-10-20. Older ones turn it on in the DNS page. [D7] |
| HTTPS certificates | Not stated on the page (UNVERIFIED, U2). Funnel, which requires them, is "available for all plans". [D8] | Enable HTTPS under HTTPS Certificates on the DNS page. [D3] The `serve` command sends the user to a consent page for unmet requirements. [D1] |
| Serve | Not stated on the Serve page or the pricing page (UNVERIFIED, U2). | None beyond HTTPS. No node attribute, unlike Funnel. [D1] [D8] |
| Reaching the port | All plans have ACLs. [D9] | None with the default policy, which allows all devices to talk. A custom policy must allow the phone to reach the machine on the served port. [D6] |
| Caller identity headers | Same as Serve. | None. The caller must be a user-owned device, not a tagged one. [D1] |
| Funnel, Services, app capabilities | Not needed. | Funnel needs a `funnel` node attribute. [D8] Services need a tagged host and approval. [D5] |

The free Personal plan allows up to 6 users. [D9]

## Unverified items

- **U1.** What identity a request from the machine to its own `ts.net` name
  gets. Code suggests the owner's login; a code comment says none. Test on
  macOS and Linux: `curl https://<own name>/` against a backend that echoes
  headers.
- **U2.** That Serve and HTTPS certificates are on the free plan. No page read
  states it. The Funnel page implies it.
- **U3.** Which admin roles may enable HTTPS certificates. The page does not
  say.
- **U4.** The client version from which a loopback backend behind
  `serve --tcp` can `whois` its peer address.
- **U5.** A docs sentence that a tailnet source address cannot be spoofed by
  another peer. Only the WireGuard config type was read.
- **U6.** That the macOS App Store client behaves the same as Linux for Serve
  to a loopback port. The docs name a macOS limit only for serving files and
  directories. [D1]
- **U7.** Whether Server-Sent Events pass through the Serve proxy without
  buffering. Not looked up. The proxy is Go's `httputil.ReverseProxy`. [C4]

## Sources

Docs:

- [D1] Tailscale Serve: <https://tailscale.com/kb/1312/serve>
- [D2] `tailscale serve` command: <https://tailscale.com/kb/1242/tailscale-serve>
- [D3] Enabling HTTPS: <https://tailscale.com/kb/1153/enabling-https>
- [D4] Tailscale CLI (`whois`, `cert`, `set --operator`): <https://tailscale.com/kb/1080/cli>
- [D5] Tailscale Services: <https://tailscale.com/kb/1552/tailscale-services>
- [D6] Access control: <https://tailscale.com/kb/1018/acls>
- [D7] MagicDNS: <https://tailscale.com/kb/1081/magicdns>
- [D8] Tailscale Funnel: <https://tailscale.com/kb/1223/funnel>
- [D9] Pricing: <https://tailscale.com/pricing>

Code, all in <https://github.com/tailscale/tailscale> at commit `b3c6c81`:

- [C1] `ipn/ipnlocal/serve.go`, `tcpHandlerForServeTCP`
- [C2] `ipn/ipnlocal/serve.go`, `getTLSServeCertForPort`
- [C3] `ipn/ipnlocal/serve.go`, `getServeHandler` and `webServerConfig`
- [C4] `ipn/ipnlocal/serve.go`, `proxyHandlerForBackend` and
  `addProxyForwardedHeaders`
- [C5] `ipn/ipnlocal/serve.go`, `addTailscaleIdentityHeaders`,
  `delHeaderVariants`, `encTailscaleHeaderValue`, `addAppCapabilitiesHeader`
- [C6] `ipn/localapi/localapi.go`, `serveWhoIsWithBackend`;
  `client/local/local.go`, `WhoIs`
- [C7] `client/tailscale/apitype/apitype.go`, `WhoIsResponse`
- [C8] `paths/paths.go`, `DefaultTailscaledSocket`
- [C9] `safesocket/safesocket_darwin.go`
- [C10] `tsnet/tsnet.go`, `ListenTLS` and `LocalClient`
- [C11] `ipn/ipnlocal/serve.go`, the TCP forward branch of
  `tcpHandlerForServeTCP` (`ProxyMapper().RegisterConn`)
- [C12] `wgengine/wgcfg/config.go`, `Peer.AllowedIPs`
- [C13] `ipn/ipnlocal/serve.go`, `localListener` and `newServeListener`
- [C14] `ipn/ipnlocal/node_backend.go`, `updateNodeByAddrLocked`;
  `ipn/ipnlocal/local.go`, `WhoIs`
