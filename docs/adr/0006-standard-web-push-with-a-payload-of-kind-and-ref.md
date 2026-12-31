# Push is standard Web Push, with a payload of the entry's kind and the work item's ref

A new inbox entry reaches a subscribed device as a push notification, also with the app closed. The factory sends it by standard Web Push: it makes one VAPID key pair at its first start, keeps it, and posts to the endpoint that the device's browser gave. A push carries only the entry's kind, the entry's id and the work item's ref. The service worker builds the text from the kind and the ref, for example "Question waiting" and "#123", and uses the id, a number that says nothing of the work, as the notification's tag and to open the entry on a tap. We chose standard Web Push because it needs no endpoint that the internet can reach, so it works for a factory that only a tailnet reaches. We chose the small payload because it crosses Apple's or Google's push service, and a work item may come from a private tracker.

## Considered Options

- **A Firebase project or a native app:** rejected because neither is needed. A browser's own push service takes a post signed with the factory's VAPID key, with no account at Apple or Google.
- **A payload with the entry's title or text:** rejected. The payload is encrypted for the device, and still no title, body or project name leaves the machine for an outside service.
- **A push with no content, after which the service worker fetches the entry from the factory:** rejected because iOS takes the permission away from a subscription whose push shows nothing, and the phone may be off the tailnet when the push arrives. The service worker never asks the factory before it shows the notification.

## Consequences

- The text of a notification is generic. The dev learns the kind and the ref, and opens the app for the rest. A Notice with no work item carries its kind and its id alone.
- Every new inbox entry pushes, of every kind, and every push shows a notification, also with the app on screen. A subscribed browser therefore stops raising its own desktop notification.
- The VAPID key pair lives with the factory's data. A new key pair breaks every subscription, and each device then has to subscribe again.
- The factory makes outbound requests to the push services of the browsers, such as `fcm.googleapis.com` and `*.push.apple.com`. Nothing calls the factory.
- A push arrives with the tailnet off. A tap then opens an app that cannot reach the factory, and it shows its full-screen notice.
- On iOS, push works only in the installed app, and the permission is asked only after a tap. So one button in the installed app is the only way to subscribe.
- The VAPID contact is the address of this repository on GitHub. No email address is in the binary or in a setting.
- A push service answer of 404 or 410 deletes that subscription. Any other failure is logged, and the other devices still get theirs.
- The subscribed devices are a list apart from the trusted devices, so a lost phone is two Removes.
- Nothing was tried against this factory. Delivery on Android, and a tap on iOS with the tailnet off, are not confirmed.
