# PWA install and web push on a tailnet-only host

Research date: 2026-12-29. Ticket: issue 152. Scope: the factory serves its
page, API and event stream on one port, and phase 2 makes it reachable only
over Tailscale, with no public endpoint. This file answers what a phone needs
to install the page as an app, whether web push works in that setup, and what
the installed app shows when the tailnet is off.

## How to read this file

- Sources are primary: MDN, WebKit and Apple documentation, Chrome
  documentation, the IETF RFCs for Web Push, and Tailscale documentation. Each
  claim carries a tag such as `[S3]` (see Sources).
- Nothing here was run on a phone or against a push service.
- **UNVERIFIED** marks a claim that no source read for this file states. Treat
  each one as a test to run on a real device before the spec depends on it.
  They are collected in "Unverified items" near the end.

## Short answers

1. **Install needs HTTPS and a manifest.** A plain `http://` tailnet address is
   not enough. The page must be served over `https` (only `localhost` and
   loopback are exempt) [S1].
2. **A `ts.net` certificate is an ordinary Let's Encrypt certificate** [S10].
   No source names `ts.net` as a special case in either browser, and none
   needs to: the browser sees a certificate from a public authority. The
   cost is that the machine name becomes public in Certificate Transparency
   logs [S10].
3. **Android Chrome** needs these manifest members: `name` or `short_name`,
   `icons` with a 192px and a 512px icon, `start_url`, `display`, and no
   `prefer_related_applications: true` [S1] [S2]. A service worker is no
   longer needed to install from the menu [S3].
4. **iOS Safari** installs from the Share menu only. For web push, the manifest
   must set `display` to `standalone` or `fullscreen`, and the user must add
   the app to the Home Screen first [S5].
5. **Web push works with no public endpoint.** The server only makes outbound
   HTTPS requests to the push service that each browser picked [S13] [S9].
   The push service never calls the server. The phone gets the message over
   its own connection to Apple or Google, not over the tailnet.
6. **The server stores** one VAPID key pair, and for each device the
   subscription `endpoint`, the `p256dh` key and the `auth` secret [S9] [S8].
7. **The server calls** `fcm.googleapis.com` for Chrome [S17] and a subdomain
   of `push.apple.com` for Safari [S6] [S9]. No Apple Developer membership
   [S5] and no Firebase project [S17] is needed.
8. **iOS adds:** installed app only, permission asked from a tap, and every
   push must show a notification or Safari revokes the permission [S5] [S9].
9. **Tailnet off:** a notification still arrives, because it does not travel
   over the tailnet. Opening the app then fails to reach the server. What the
   user sees depends on whether a service worker cached the app shell (see
   "When the tailnet is off").

## Install

### What both platforms need

- **HTTPS.** "For a PWA to be installable it must be served using the `https`
  protocol, or from a local development environment using `localhost` or
  `127.0.0.1`" [S1]. A tailnet IP address or a bare machine name over `http`
  does not qualify.
- **Secure context for the rest.** Service workers and the Push API exist only
  in secure contexts [S7] [S8]. So HTTPS is required for push even where
  install would work without it.
- **A manifest linked from every page** with `<link rel="manifest">` [S1].

### Android Chrome

Required manifest members [S1] [S2]:

| Member | Rule |
| --- | --- |
| `name` or `short_name` | one of the two |
| `icons` | must contain a 192px and a 512px icon |
| `start_url` | present |
| `display` | `fullscreen`, `standalone`, `minimal-ui` or `window-controls-overlay` |
| `prefer_related_applications` | absent or `false` |

- MDN recommends an `id` member too [S1].
- **Service worker:** Chrome "removed the requirement to have a service worker
  that implements the fetch() method for installation from the menu", from
  Chrome 108 on Android [S3]. The automatic install prompt still wanted a
  fetch handler when that post was written [S3]. Push needs a service worker
  anyway (see below).
- **Prompt:** Chrome also wants a click or tap on the page and 30 seconds of
  viewing before it offers the prompt [S2]. Install from the browser menu is
  always there.
- **WebAPK:** Chrome on a device with Google Mobile Services installs the app
  as a WebAPK, which gives it a real entry in the launcher. Other Android
  browsers add a browser-badged shortcut instead [S1]. Chrome "requests a
  specialized server (WebAPK minting server) to generate a real Android APK"
  [S4].
- **UNVERIFIED:** whether the minting server must fetch the manifest or icons
  from the site itself. If it must, a tailnet-only site cannot get a WebAPK
  and Chrome would fall back to a shortcut. The Chromium document does not say
  what Chrome sends to that server [S4]. Test on a real Android phone.

### iOS Safari

- **How:** from the Share menu. On iOS 16.4 and later this works in Safari,
  Chrome, Edge, Firefox and Orion [S1]. Safari has no install prompt that a
  page can trigger.
- **Manifest:** for a Home Screen web app, WebKit asks for "a manifest file
  (with its `display` member set to `standalone` or `fullscreen`)" [S5].
- **iOS 26:** "By default, every website added to the Home Screen opens as a
  web app", and "there are now zero requirements for installability in Safari"
  [S14]. Keep the manifest anyway: Android needs it, and it sets the name,
  icon and start URL.
- **UNVERIFIED:** whether web push on iOS 26 works for a Home Screen app that
  has no manifest. The 16.4 rule (manifest with `standalone` or `fullscreen`)
  is the only one a source states [S5].
- **Storage:** Safari deletes a site's script-writable storage, including
  "Service Worker registrations and cache", after seven days of Safari use
  without interaction. A Home Screen web app is "not part of Safari" and has
  its own counter of days of use [S15]. So an installed app keeps its cache
  and service worker as long as it is used.

### The `ts.net` certificate

- Tailscale gets the certificate from Let's Encrypt for the name
  `<machine>.<tailnet>.ts.net`. The private key is generated and stored on the
  machine [S10].
- **UNVERIFIED as a direct statement:** no Apple, WebKit or Chrome source
  names `ts.net`. The inference is that both browsers accept it, because it
  is a normal certificate from a public authority and neither browser treats
  the install or push APIs differently per authority.
- **The name becomes public.** Every certificate is recorded in the public
  Certificate Transparency ledger, and "this includes the fully qualified
  domain name of your devices". Tailscale warns: "Do not enable the HTTPS
  feature if any of your machine names contain sensitive information" [S10].
- **Expiry:** certificates last 90 days. A certificate made with
  `tailscale cert` must be renewed by the owner [S10]. `tailscale serve`
  provisions the certificate itself [S11].
- **UNVERIFIED:** that `tailscale serve` also renews the certificate with no
  action. The Serve page says it provisions certificates, not that it renews
  them [S11].
- **Limits:** HTTPS is not available on a bare hostname such as
  `https://machine-name`, and the tailnet name cannot be changed after the
  fact [S10]. The installed app is bound to its origin, so a renamed machine
  is a new app and a new push subscription.
- **Serve is tailnet-only.** It routes traffic "from other devices on your
  Tailscale network". Funnel is the public variant and is not needed [S11].

## Web push

### Why no public endpoint is needed

The flow has three parties [S13] [S16]:

1. The page subscribes through its service worker. The browser returns a
   `PushSubscription` whose `endpoint` is a URL at the browser vendor's push
   service [S8].
2. The page sends that subscription to the factory. This call goes over the
   tailnet, like every other API call.
3. To notify, the factory sends an HTTP POST to the `endpoint` [S12]. This is
   an outbound request to the public internet.
4. The push service queues the message and delivers it to the browser on the
   phone [S13]. The phone holds that connection itself.

"Push messages are not sent directly from the app server to the device" [S13].
The server is only ever a client. The VAPID token's audience is the origin of
the push service, not the origin of the app [S16], so the app's address is not
checked by anyone.

- **UNVERIFIED:** no source says in so many words "the application server may
  be unreachable from the internet". It follows from the protocol, in which
  the push service sends nothing to the application server except the HTTP
  response [S12].

### What the server stores

| Item | Scope | Source |
| --- | --- | --- |
| VAPID key pair (ECDSA, P-256) | one for the factory, never rotated casually | [S16] |
| `endpoint` | per subscribed device | [S8] |
| `p256dh` public key | per subscribed device | [S8] [S18] |
| `auth` secret, 16 octets | per subscribed device | [S8] [S18] |

- The VAPID public key goes to the page, which passes it to
  `pushManager.subscribe()` as `applicationServerKey` [S7]. A subscription is
  tied to that key: a later push must be signed by the matching private key
  [S16]. Losing or changing the key pair breaks every subscription.
- Apple says to store "the push notification subscription endpoint and
  encryption keys together with the user's account information" [S9]. With
  one user, a table of devices is enough.

### What the server sends

One POST per device to its `endpoint` [S12]:

- **`TTL` header, required.** A push service returns 400 without it [S12].
  It is how long the service may hold the message for a device that is
  offline. Apple stores for "30 days or fewer" [S9].
- **`Authorization: vapid t=<JWT>, k=<public key>`** [S16]. The JWT is signed
  with ES256 and carries:
  - `aud`: the origin of the push service [S16].
  - `exp`: at most 24 hours ahead [S16].
  - `sub`: optional in the RFC, a `mailto:` or `https:` contact [S16]. Apple
    rejects a token whose subject "isn't a URL or mailto:" [S9], so always
    send one. It is sent to Apple and Google, so do not use a private address
    you would not give them.
  - Apple: "Don't refresh your JWT more frequently than once per hour" [S9].
- **Body:** the payload, encrypted with the device's `p256dh` key and `auth`
  secret, with `Content-Encoding: aes128gcm` [S18]. The push service cannot
  read it [S18] [S8].
- **Size:** a push service need not accept more than 4096 octets, which
  leaves at most 3993 octets of plaintext [S18]. Apple's limit is 4 KB [S9].
  Send a title, a short body and a URL, not the run's data.
- **Optional:** `Urgency` (`very-low`, `low`, `normal`, `high`) and `Topic`
  (at most 32 characters; a new message replaces a pending one with the same
  topic) [S12] [S9]. A topic per run keeps a phone that was offline from
  getting a stack of stale notifications.

Responses the server must handle [S12] [S9] [S19]:

| Status | Meaning | Action |
| --- | --- | --- |
| 201 | accepted, not yet delivered | none |
| 400 | bad request, for example no `TTL` | fix the request |
| 403 | Apple: bad JWT or key mismatch | fix the token |
| 404, 410 | subscription expired or removed | delete the stored subscription |
| 413 | payload too large | shorten it |
| 429 | rate limit | retry later |

A 201 does not mean the phone got the message [S12].

### Which outside services the server calls

| Browser | Push service host | Source |
| --- | --- | --- |
| Chrome on Android | `fcm.googleapis.com` | [S17] |
| Safari and Home Screen web apps on iOS | a subdomain of `push.apple.com` | [S6] [S9] |

- The server does not choose: it posts to whatever `endpoint` the browser
  returned [S8]. Apple says to allow `https://*.push.apple.com` if outbound
  access is limited [S9]. An outbound allow list on the factory machine must
  include both hosts.
- No account is needed at either. Apple: "You do not need to be a member of
  the Apple Developer Program" [S5]. Chrome with a VAPID key needs no Google
  or Firebase project [S17].
- Each service learns: that a push happened, when, its size, the `sub`
  contact and the VAPID public key. It does not learn the content [S18].

### What the page must do

- Register a service worker and call `pushManager.subscribe()` with
  `userVisibleOnly: true` and the VAPID public key. Chrome rejects the call
  otherwise [S7].
- Handle the `push` event in the service worker and call
  `showNotification()` every time [S13]. "All browsers require push events to
  be user visible" [S13].
- Handle `notificationclick` to open or focus the app [S13].

### What iOS adds

- **Installed app only.** Web push on iOS and iPadOS is for Home Screen web
  apps, from 16.4 [S5] [S9]. A tab in Safari on the phone gets no push. The
  page should detect that it is not installed and show how to add it to the
  Home Screen, not a button that cannot work.
- **Permission from a tap.** The request must be "in response to direct user
  interaction" [S5]. Apple: "call the push subscription method immediately
  from the gesture's event handler code" [S9]. Do not await other work
  between the tap and the call.
- **No silent push, with a penalty.** "Safari doesn't support invisible push
  notifications. Present push notifications to the user immediately after
  your service worker receives them. If you don't, Safari revokes the push
  notification permission for your site" [S9]. So the service worker must not
  first fetch details from the factory before it shows the notification: with
  the tailnet off that fetch fails. Put everything the notification needs in
  the payload.
- **Declarative Web Push** removes that risk. The payload is JSON with
  `"web_push": 8030`, a `notification` object with a required `title`, and a
  required `navigate` URL. The system shows it with no service worker code,
  and "there is no penalty for service workers failing to display a
  notification". It works from iOS 18.4 and is backward compatible: a browser
  that does not know the format hands the same JSON to the `push` handler
  [S20]. Recommended payload shape for both platforms.
- **Badge:** `setAppBadge` and `clearAppBadge` work in a Home Screen web app
  [S5].
- **Focus:** notifications from a web app follow the user's Focus settings
  [S5]. A run that needs the user may stay quiet during a Focus.

## When the tailnet is off

What the sources state:

- **Push still arrives.** Delivery runs from the push service to the phone
  [S13], not through the tailnet. The factory can also still send, since it
  needs only outbound internet.
- **Opening the app needs the tailnet.** Every request to the factory fails.
- **Without a service worker cache**, the browser has nothing to show.
  Android Chrome 109 and later shows a generated page with the app's icon and
  "You are offline" when an installed app has no offline handling and "the
  user is offline" [S21].
- **With a service worker that caches the app shell**, the page loads from the
  cache and only the API and event stream calls fail [S13]. The page can then
  show its own "Turn Tailscale on" state and retry.

Unverified:

- **UNVERIFIED:** that Chrome's default offline page also appears when the
  phone is online but the host cannot be reached or resolved. The Chrome post
  speaks only of the user being offline [S21].
- **UNVERIFIED:** what an iOS Home Screen web app shows when its start URL
  cannot be loaded and nothing is cached. No WebKit or Apple source read here
  describes it.
- **UNVERIFIED:** how a `ts.net` name fails with Tailscale off (no DNS answer,
  or an answer with an unreachable address). The Tailscale pages read here
  say devices signed in to the tailnet resolve the names [S22], not what
  others get.
- **UNVERIFIED:** whether tapping a notification with the tailnet off opens
  the cached shell on iOS, or an error.

What this means for the design:

- Cache the app shell in the service worker, so that "tailnet off" is a state
  the page draws, on both platforms, and not a browser error page.
- Never make the notification depend on a request to the factory.
- A notification that arrives with the tailnet off is still useful: it tells
  the user to turn Tailscale on.

## Unverified items

Each is a test to run on a real phone before the spec depends on it.

1. Android Chrome installs a tailnet-only site as a WebAPK, not as a shortcut.
2. iOS and Android browsers accept the `ts.net` certificate with no warning
   (inferred, not stated by a browser vendor).
3. `tailscale serve` renews its certificate with no action.
4. Web push on iOS 26 for a Home Screen app with no manifest.
5. No push service requires the application server to be reachable (inferred
   from the protocol).
6. Chrome's default offline page when the phone is online but the tailnet is
   off.
7. What an iOS Home Screen web app shows when the host is unreachable and
   nothing is cached.
8. How a `ts.net` name fails to resolve or connect with Tailscale off.
9. What a notification tap does on iOS with the tailnet off.
10. The 403 row in the status table comes from Apple's error list as read
    through a summary; check the exact status per error on Apple's page [S9].

## Sources

- [S1] MDN, "Making PWAs installable".
  <https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Making_PWAs_installable>
- [S2] web.dev, "What does it take to be installable?".
  <https://web.dev/articles/install-criteria>
- [S3] Chrome for Developers, "Revisiting Chrome's installability criteria".
  <https://developer.chrome.com/blog/update-install-criteria>
- [S4] Chromium source, "Android Web App Architectures (WebAPK and TWA)".
  <https://chromium.googlesource.com/chromium/src/+/main/components/webapps/docs/android_architecture.md>
- [S5] WebKit, "Web Push for Web Apps on iOS and iPadOS".
  <https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/>
- [S6] WebKit, "Meet Web Push".
  <https://webkit.org/blog/12945/meet-web-push/>
- [S7] MDN, "PushManager: subscribe() method".
  <https://developer.mozilla.org/en-US/docs/Web/API/PushManager/subscribe>
- [S8] MDN, "PushSubscription".
  <https://developer.mozilla.org/en-US/docs/Web/API/PushSubscription>
- [S9] Apple Developer Documentation, "Sending web push notifications in web
  apps and browsers".
  <https://developer.apple.com/documentation/usernotifications/sending-web-push-notifications-in-web-apps-and-browsers>
- [S10] Tailscale, "Enabling HTTPS". <https://tailscale.com/kb/1153/enabling-https>
- [S11] Tailscale, "Tailscale Serve". <https://tailscale.com/kb/1312/serve>
- [S12] RFC 8030, "Generic Event Delivery Using HTTP Push".
  <https://www.rfc-editor.org/rfc/rfc8030.html>
- [S13] MDN, "Offline and background operation".
  <https://developer.mozilla.org/en-US/docs/Web/Progressive_web_apps/Guides/Offline_and_background_operation>
- [S14] WebKit, "WebKit Features in Safari 26.0".
  <https://webkit.org/blog/17333/webkit-features-in-safari-26-0/>
- [S15] WebKit, "Full Third-Party Cookie Blocking and More".
  <https://webkit.org/blog/10218/full-third-party-cookie-blocking-and-more/>
- [S16] RFC 8292, "Voluntary Application Server Identification (VAPID) for
  Web Push". <https://www.rfc-editor.org/rfc/rfc8292.html>
- [S17] web.dev, "Push notifications FAQ" and Chrome for Developers, "Use Web
  Push". <https://web.dev/articles/push-notifications-faq> and
  <https://developer.chrome.com/docs/extensions/how-to/integrate/web-push>
  (read through search result excerpts, not in full).
- [S18] RFC 8291, "Message Encryption for Web Push".
  <https://www.rfc-editor.org/rfc/rfc8291.html>
- [S19] web.dev, "The Web Push Protocol".
  <https://web.dev/articles/push-notifications-web-push-protocol> (its header
  list describes the older `aesgcm` encoding; the RFCs are the authority).
- [S20] WebKit, "Meet Declarative Web Push".
  <https://webkit.org/blog/16535/meet-declarative-web-push/>
- [S21] Chrome for Developers, "Basic offline page for web apps on Chrome
  Android". <https://developer.chrome.com/blog/default-offline>
- [S22] Tailscale, "MagicDNS". <https://tailscale.com/kb/1081/magicdns>
